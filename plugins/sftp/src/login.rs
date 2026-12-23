//! Proving to the server who the user is.

use crate::{Settings, convert};
use ferro_plugin::{
    Answer, Field, FieldKind, Question, Text, User, keys,
    vfs::{ErrorKind, Result, VfsError},
};
use russh::{
    MethodKind, MethodSet, Signer,
    client::{AuthResult, Handle, KeyboardInteractiveAuthResponse as Response, Prompt},
    keys::{
        HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, agent::AgentIdentity,
        decode_secret_key,
    },
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Key of the password that protects a file with a key.
pub const PASSPHRASE: &str = "passphrase";
/// How often to ask for something that turns out to be wrong.
const TRIES: usize = 3;
/// Files that OpenSSH looks for as well.
const USUAL_FILES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

impl Secrets {
    pub fn new(password: Option<String>, passphrase: Option<String>) -> Self {
        Self {
            password,
            passphrase,
            ..Self::default()
        }
    }
}

type Server = Handle<crate::host_key::Watch>;

/// What proves who the user is. It grows with every answer, so that a lost
/// connection can be restored without asking again.
#[derive(Default)]
pub struct Secrets {
    pub password: Option<String>,
    pub passphrase: Option<String>,
    /// Keys from files that needed a passphrase.
    opened: HashMap<PathBuf, Arc<PrivateKey>>,
    /// Set after servers hung up because too many keys were tried.
    pub skip_keys: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    File { path: PathBuf, is_chosen: bool },
    Agent,
    Dialog,
    Password,
}

impl Step {
    fn method(&self) -> MethodKind {
        match self {
            Self::File { .. } | Self::Agent => MethodKind::PublicKey,
            Self::Dialog => MethodKind::KeyboardInteractive,
            Self::Password => MethodKind::Password,
        }
    }
}

/// How the server took an attempt.
enum Outcome {
    Accepted,
    /// It wants something, else or in addition.
    Wants {
        methods: MethodSet,
        is_closer: bool,
    },
}

impl From<AuthResult> for Outcome {
    fn from(result: AuthResult) -> Self {
        match result {
            AuthResult::Success => Self::Accepted,
            AuthResult::Failure {
                remaining_methods: methods,
                partial_success: is_closer,
            } => Self::Wants { methods, is_closer },
        }
    }
}

pub struct Login<'a> {
    pub server: &'a mut Server,
    pub settings: &'a Settings,
    pub secrets: &'a mut Secrets,
    pub user: &'a dyn User,
}

impl Login<'_> {
    pub async fn run(mut self) -> Result<()> {
        // This also tells what the server offers.
        let user = &self.settings.user;
        let result = self.server.authenticate_none(user).await;
        let mut outcome = Outcome::from(result.map_err(convert::ssh_error)?);
        let mut steps = self.steps();
        loop {
            let Outcome::Wants { methods, is_closer } = outcome else {
                return Ok(());
            };
            if is_closer {
                log::info!("the server also wants one of {methods:?}");
            }
            if methods.is_empty() {
                // This is what the library makes of a closed connection.
                return Err(VfsError::new(
                    ErrorKind::ConnectionFailed,
                    "the server ended the login",
                ));
            }
            let is_possible = |step: &Step| methods.contains(&step.method());
            let Some(step) = steps.iter().position(is_possible) else {
                return Err(ErrorKind::AuthFailed.into());
            };
            let step = steps.remove(step).expect("position is valid");
            log::debug!("logging in with {step:?}");
            let wanted = match &step {
                Step::File { path, is_chosen } => self.key_file(path, *is_chosen).await?,
                Step::Agent => self.agent().await?,
                Step::Dialog => self.dialog(&mut steps).await?,
                Step::Password => self.password().await?,
            };
            outcome = wanted.unwrap_or(Outcome::Wants {
                methods,
                is_closer: false,
            });
        }
    }

    /// What to try, in this order as far as the server allows it. Asking the user
    /// comes last.
    fn steps(&self) -> VecDeque<Step> {
        let mut keys = Vec::new();
        if let Some(path) = &self.settings.key_file {
            keys.push(Step::File {
                path: path.clone(),
                is_chosen: true,
            });
        } else if !self.secrets.skip_keys {
            keys.push(Step::Agent);
            if let Some(folder) = &self.settings.ssh_folder {
                let files = USUAL_FILES.map(|name| folder.join(name)).into_iter();
                keys.extend(files.filter(|path| path.is_file()).map(|path| Step::File {
                    path,
                    is_chosen: false,
                }));
            }
        }
        let passwords = vec![Step::Dialog, Step::Password];
        // Servers hang up after a few keys they do not know.
        let is_password_first = self.settings.key_file.is_none() && self.secrets.password.is_some();
        let (first, second) = if is_password_first {
            (passwords, keys)
        } else {
            (keys, passwords)
        };
        first.into_iter().chain(second).collect()
    }

    fn ask(&self, question: Question) -> Result<Answer> {
        self.user
            .ask(&question)
            .map_err(|refusal| match refusal.kind {
                // Without an answer there is nothing to log in with.
                ErrorKind::Cancelled => ErrorKind::AuthFailed.into(),
                _ => refusal,
            })
    }

    fn question(&self, text: Text, fields: Vec<Field>) -> Question {
        let name = format!("{}@{}", self.settings.user, self.settings.host);
        Question {
            title: Text::new(&format!("Log in as {name}")).with("zh-TW", &format!("登入 {name}")),
            text,
            fields,
            accept: Text::new("Log in").with("zh-TW", "登入"),
            ..Default::default()
        }
    }

    async fn password(&mut self) -> Result<Option<Outcome>> {
        if let Some(password) = self.secrets.password.clone() {
            return Ok(Some(self.send_password(password).await?));
        }
        for attempt in 0..TRIES {
            let label = Text::new("Password").with("zh-TW", "密碼");
            let field = Field::new(keys::PASSWORD, label, FieldKind::Password);
            let answer = self.ask(self.question(again(attempt), vec![field]))?;
            let password = answer.get(keys::PASSWORD).to_owned();
            // Kept before sending, in case the connection was lost meanwhile.
            self.secrets.password = Some(password.clone());
            let outcome = self.send_password(password).await?;
            if !matches!(
                &outcome,
                Outcome::Wants {
                    is_closer: false,
                    ..
                }
            ) {
                return Ok(Some(outcome));
            }
            self.secrets.password = None;
        }
        Err(ErrorKind::AuthFailed.into())
    }

    async fn send_password(&mut self, password: String) -> Result<Outcome> {
        let user = &self.settings.user;
        let result = self.server.authenticate_password(user, password).await;
        Ok(result.map_err(convert::ssh_error)?.into())
    }

    /// Lets the server ask whatever it wants.
    async fn dialog(&mut self, steps: &mut VecDeque<Step>) -> Result<Option<Outcome>> {
        let mut known = self.secrets.password.clone();
        for attempt in 0..TRIES {
            let mut asked_user = false;
            let mut used_known = false;
            let user = &self.settings.user;
            let response = self
                .server
                .authenticate_keyboard_interactive_start(user, None);
            let mut response = response.await.map_err(convert::ssh_error)?;
            loop {
                let (name, instructions, prompts) = match response {
                    Response::Success => return Ok(Some(Outcome::Accepted)),
                    Response::Failure {
                        remaining_methods: methods,
                        partial_success: is_closer,
                    } => {
                        let outcome = Outcome::Wants { methods, is_closer };
                        if is_closer || !(asked_user || used_known) {
                            // Either it helped, or the server did not even ask.
                            return Ok(Some(outcome));
                        }
                        // The same password would be refused again.
                        steps.retain(|step| *step != Step::Password);
                        if used_known {
                            return Ok(Some(outcome));
                        }
                        break;
                    }
                    Response::InfoRequest {
                        name,
                        instructions,
                        prompts,
                    } => (name, instructions, prompts),
                };
                let is_password = matches!(&prompts[..], [Prompt { echo: false, .. }]);
                let answers = if prompts.is_empty() {
                    Vec::new()
                } else if let Some(password) = known.take_if(|_| is_password) {
                    used_known = true;
                    vec![password]
                } else {
                    // A wrong answer shows only now.
                    let attempt = if asked_user { 0 } else { attempt };
                    asked_user = true;
                    self.ask_prompts(&name, &instructions, &prompts, attempt)?
                };
                let next = self
                    .server
                    .authenticate_keyboard_interactive_respond(answers);
                response = next.await.map_err(convert::ssh_error)?;
            }
            self.secrets.password = None;
        }
        Err(ErrorKind::AuthFailed.into())
    }

    fn ask_prompts(
        &mut self,
        name: &str,
        instructions: &str,
        prompts: &[Prompt],
        attempt: usize,
    ) -> Result<Vec<String>> {
        let mut texts: Vec<_> = [name, instructions].map(clean).into();
        texts.retain(|text| !text.is_empty());
        let text = if texts.is_empty() {
            again(attempt)
        } else {
            Text::new(&texts.join("\n"))
        };
        let mut fields = Vec::new();
        for (index, prompt) in prompts.iter().enumerate() {
            let label = clean(&prompt.prompt);
            let label = label.trim_end_matches(':');
            // Only this one is worth keeping. Codes work once.
            let is_password = !prompt.echo && label.to_lowercase().contains("password");
            let (key, label) = if is_password {
                let label = Text::new(label).with("zh-TW", "密碼");
                (keys::PASSWORD.to_owned(), label)
            } else {
                (format!("answer {index}"), Text::new(label))
            };
            let kind = if prompt.echo {
                FieldKind::Text
            } else {
                FieldKind::Password
            };
            fields.push(Field::new(&key, label, kind));
        }
        let keys: Vec<_> = fields.iter().map(|field| field.key.clone()).collect();
        let answer = self.ask(self.question(text, fields))?;
        if let Some(password) = answer.values.get(keys::PASSWORD) {
            self.secrets.password = Some(password.clone());
        }
        Ok(keys.iter().map(|key| answer.get(key).to_owned()).collect())
    }

    /// Logs in with a key from a file.
    async fn key_file(&mut self, path: &Path, is_chosen: bool) -> Result<Option<Outcome>> {
        let key = match self.secrets.opened.get(path) {
            Some(key) => key.clone(),
            None => match self.open_key(path, is_chosen).await {
                Ok(Some(key)) => key,
                Ok(None) => return Ok(None),
                Err(refusal) if is_chosen || refusal.kind == ErrorKind::ConnectionFailed => {
                    return Err(refusal);
                }
                // Nobody asked for this file.
                Err(refusal) => {
                    log::info!("cannot use {}: {refusal}", path.display());
                    return Ok(None);
                }
            },
        };
        let hash = self.rsa_hash(key.public_key()).await?;
        let key = PrivateKeyWithHashAlg::new(key, hash);
        let user = &self.settings.user;
        let result = self.server.authenticate_publickey(user, key).await;
        Ok(Some(result.map_err(convert::ssh_error)?.into()))
    }

    /// Reads a key. Returns `None` if it needs a passphrase and the server would not
    /// accept it anyway.
    async fn open_key(&mut self, path: &Path, is_chosen: bool) -> Result<Option<Arc<PrivateKey>>> {
        let failed = |error: String| {
            let kind = ErrorKind::AuthFailed;
            VfsError::new(kind, format!("{}: {error}", path.display()))
        };
        let text = std::fs::read_to_string(path).map_err(|error| failed(error.to_string()))?;
        match decode(&text, None) {
            Ok(key) => return Ok(Some(Arc::new(key))),
            Err(_) if is_encrypted(&text) => {}
            Err(error) => return Err(failed(error.to_string())),
        }
        if let Some(public) = public_part(path, &text)
            && !self.would_accept(&public).await?
        {
            return Ok(None);
        }
        if let Some(passphrase) = &self.secrets.passphrase
            && let Ok(key) = decode(&text, Some(passphrase))
        {
            return Ok(Some(self.keep(path, key)));
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        for attempt in 0..TRIES {
            let label = Text::new(&format!("Passphrase of the key {name}"))
                .with("zh-TW", &format!("金鑰 {name} 的通行碼"));
            // Only the passphrase of the chosen file belongs to this connection.
            let key = if is_chosen { PASSPHRASE } else { "answer" };
            let field = Field::new(key, label, FieldKind::Password);
            let answer = self.ask(self.question(again(attempt), vec![field]))?;
            if let Ok(key) = decode(&text, Some(answer.get(key))) {
                return Ok(Some(self.keep(path, key)));
            }
        }
        Err(ErrorKind::AuthFailed.into())
    }

    fn keep(&mut self, path: &Path, key: PrivateKey) -> Arc<PrivateKey> {
        let key = Arc::new(key);
        self.secrets.opened.insert(path.to_owned(), key.clone());
        key
    }

    /// Whether the server knows a key, before the user has to unlock it.
    async fn would_accept(&mut self, key: &PublicKey) -> Result<bool> {
        let hash = self.rsa_hash(key).await?;
        let user = &self.settings.user;
        let mut probe = Probe;
        let result = self
            .server
            .authenticate_publickey_with(user, key.clone(), hash, &mut probe);
        match result.await {
            Err(ProbeEnd::Wanted) => Ok(true),
            Ok(_) => Ok(false),
            Err(ProbeEnd::Lost) => Err(ErrorKind::ConnectionFailed.into()),
        }
    }

    /// The best way of signing with an RSA key that the server knows.
    async fn rsa_hash(&self, key: &PublicKey) -> Result<Option<HashAlg>> {
        if !key.algorithm().is_rsa() {
            return Ok(None);
        }
        let best = self.server.best_supported_rsa_hash().await;
        // Servers that do not tell are from before there was a choice.
        Ok(best.map_err(convert::ssh_error)?.flatten())
    }

    /// Logs in with the keys of a running agent.
    async fn agent(&mut self) -> Result<Option<Outcome>> {
        let Some(mut agent) = agent::connect(self.settings.agent.as_deref()).await else {
            return Ok(None);
        };
        let identities = match agent.request_identities().await {
            Ok(identities) => identities,
            Err(error) => {
                log::info!("the agent does not answer: {error}");
                return Ok(None);
            }
        };
        let mut last = None;
        for identity in identities {
            let hash = self.rsa_hash(&identity.public_key()).await?;
            let user = &self.settings.user;
            let result = match &identity {
                AgentIdentity::PublicKey { key, .. } => {
                    let key = key.clone();
                    self.server
                        .authenticate_publickey_with(user, key, hash, &mut agent)
                        .await
                }
                AgentIdentity::Certificate { certificate, .. } => {
                    let certificate = certificate.clone();
                    self.server
                        .authenticate_certificate_with(user, certificate, hash, &mut agent)
                        .await
                }
            };
            let outcome = match result {
                Ok(result) => Outcome::from(result),
                // For example because the user did not allow it.
                Err(error) => {
                    log::info!("the agent did not sign: {error}");
                    continue;
                }
            };
            let goes_on = matches!(&outcome, Outcome::Wants { is_closer: false, methods }
                if methods.contains(&MethodKind::PublicKey));
            last = Some(outcome);
            if !goes_on {
                break;
            }
        }
        Ok(last)
    }
}

/// Stops when the server would accept a signature.
struct Probe;

enum ProbeEnd {
    Wanted,
    Lost,
}

impl From<russh::SendError> for ProbeEnd {
    fn from(_: russh::SendError) -> Self {
        Self::Lost
    }
}

impl Signer for Probe {
    type Error = ProbeEnd;

    async fn auth_sign(
        &mut self,
        _key: &AgentIdentity,
        _hash: Option<HashAlg>,
        _to_sign: Vec<u8>,
    ) -> Result<Vec<u8>, ProbeEnd> {
        Err(ProbeEnd::Wanted)
    }
}

mod agent {
    use russh::keys::agent::client::{AgentClient, AgentStream};
    use std::ffi::OsStr;

    type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

    #[cfg(unix)]
    pub async fn connect(address: Option<&OsStr>) -> Option<Agent> {
        match AgentClient::connect_uds(address?).await {
            Ok(agent) => Some(agent.dynamic()),
            Err(error) => {
                log::info!("no agent: {error}");
                None
            }
        }
    }

    /// Tries the one of Windows 10 and later, and then Pageant, which belongs to
    /// PuTTY.
    #[cfg(windows)]
    pub async fn connect(address: Option<&OsStr>) -> Option<Agent> {
        let pipe = address.unwrap_or(OsStr::new(r"\\.\pipe\openssh-ssh-agent"));
        if let Ok(agent) = AgentClient::connect_named_pipe(pipe).await {
            return Some(agent.dynamic());
        }
        match AgentClient::connect_pageant().await {
            Ok(agent) => Some(agent.dynamic()),
            Err(error) => {
                log::info!("no agent: {error}");
                None
            }
        }
    }
}

/// Says that the last answer was wrong, if there was one.
fn again(attempt: usize) -> Text {
    if attempt == 0 {
        Text::default()
    } else {
        Text::new("That was not right. Please try again.").with("zh-TW", "不正確，請再試一次。")
    }
}

/// Text from a server, without anything that could change how it is shown.
fn clean(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let visible = line.chars().filter(|character| !character.is_control());
        visible.collect::<String>().trim().to_owned()
    });
    lines
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(text: &str, passphrase: Option<&str>) -> Result<PrivateKey, russh::keys::Error> {
    let key = decode_secret_key(text, passphrase)?;
    if key.is_encrypted() {
        return Err(russh::keys::Error::KeyIsEncrypted);
    }
    Ok(key)
}

fn is_encrypted(text: &str) -> bool {
    match PrivateKey::from_openssh(text) {
        Ok(key) => key.is_encrypted(),
        Err(_) => {
            text.contains("BEGIN ENCRYPTED PRIVATE KEY")
                || text.contains("Proc-Type: 4,ENCRYPTED")
                || (text.contains("\nEncryption: ") && !text.contains("\nEncryption: none"))
        }
    }
}

/// The public half of an encrypted key, if it can be read without the passphrase.
fn public_part(path: &Path, text: &str) -> Option<PublicKey> {
    if let Ok(key) = PrivateKey::from_openssh(text) {
        return Some(key.public_key().clone());
    }
    let mut name = path.file_name()?.to_owned();
    name.push(".pub");
    PublicKey::read_openssh_file(path.with_file_name(name)).ok()
}
