//! Servers: plugins that know how to talk to them, saved addresses, and open
//! connections.

use crate::{
    background::Task,
    i18n::t,
    secrets::Secrets,
    settings::{Proxy, Storage},
};
use egui::Context;
use ferro_core::Location;
use ferro_plugin::{
    Answer, ConnectRequest, FieldKind, Manifest, Question, User, host::LoadedPlugin, keys,
};
use ferro_vfs::{ErrorKind, Result, VPath, Vfs, VfsError};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const SITES: &str = "sites.json";
/// Stands for the proxy server where passwords are kept. No site has this number.
const PROXY: u64 = u64::MAX;

/// The filled-in form of a plugin.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Site {
    /// The time when it was created, so that no other site ever gets the
    /// password of one that was removed.
    pub id: u64,
    /// Given by the user. May be empty.
    pub name: String,
    pub plugin: String,
    /// Everything but passwords.
    pub values: BTreeMap<String, String>,
    /// Whether the system keeps the password.
    pub has_secret: bool,
    /// Whether to connect directly although there is a proxy server.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub without_proxy: bool,
}

impl Site {
    pub fn new(manifest: &Manifest) -> Self {
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let defaults = manifest.fields.iter().filter(|f| !f.default.is_empty());
        Self {
            id: time.map_or(0, |time| time.as_micros() as u64),
            name: String::new(),
            plugin: manifest.id.clone(),
            values: defaults
                .map(|field| (field.key.clone(), field.default.clone()))
                .collect(),
            has_secret: false,
            without_proxy: false,
        }
    }

    pub fn title(&self) -> String {
        let value = |key: &str| self.values.get(key).map_or("", String::as_str);
        let host = value(keys::HOST);
        let host = host.split_once("://").map_or(host, |(_, host)| host);
        match (self.name.trim(), host, value(keys::USER)) {
            ("", "", _) => t().network.to_owned(),
            ("", host, "") => host.to_owned(),
            ("", host, user) => format!("{user}@{host}"),
            (name, ..) => name.to_owned(),
        }
    }
}

/// What must not be written into a file, by the key of its field.
pub type Secret = BTreeMap<String, String>;

pub struct Session {
    pub site: Site,
    pub fs: Arc<dyn Vfs>,
}

impl Session {
    pub fn home(&self) -> Location {
        Location::new(self.fs.clone(), self.fs.home())
    }
}

/// A connection that has just been made.
pub struct Connected {
    pub fs: Arc<dyn Vfs>,
    /// The secret that was used, without answers to questions.
    pub secret: Secret,
}

/// A connection that is being made. Dropping it leaves questions unanswered, which
/// ends the attempt.
pub struct Connecting {
    work: Task<Connected>,
    questions: Receiver<Asked>,
}

impl Connecting {
    /// The result, once, as soon as there is one.
    pub fn poll(&self) -> Option<Result<Connected>> {
        self.work.poll()
    }

    /// The next question of the plugin, which waits for the answer.
    pub fn question(&self) -> Option<Asked> {
        self.questions.try_recv().ok()
    }
}

pub struct Asked {
    pub question: Question,
    reply: Sender<Answer>,
}

impl Asked {
    pub fn answer(self, values: BTreeMap<String, String>) {
        // Fails if the plugin has given up.
        let _ = self.reply.send(Answer { values });
    }
}

/// Passes questions on to the window.
struct Window {
    questions: Mutex<Sender<Asked>>,
    context: Context,
}

impl User for Window {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let (reply, answer) = channel();
        let question = question.clone();
        let questions = self
            .questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Neither works anymore once the form is closed.
        let sent = questions.send(Asked { question, reply });
        drop(questions);
        self.context.request_repaint();
        let answer = sent.ok().and_then(|()| answer.recv().ok());
        answer.ok_or_else(|| ErrorKind::Cancelled.into())
    }
}

type Loaded = (Vec<Arc<LoadedPlugin>>, Vec<(PathBuf, VfsError)>);

pub struct Network {
    storage: Storage,
    secrets: Arc<dyn Secrets>,
    loading: Option<Task<Loaded>>,
    pub plugins: Vec<Arc<LoadedPlugin>>,
    /// Where the user can put more plugins.
    pub plugin_folder: Option<PathBuf>,
    /// Files that are no usable plugins, and why.
    pub failed: Vec<(PathBuf, VfsError)>,
    pub sites: Vec<Site>,
    pub sessions: Vec<Session>,
    pub proxy: Proxy,
    /// The password for it, if it was typed since the program was started.
    pub proxy_password: Option<String>,
    /// Whether the keyring does not know it yet.
    is_password_new: bool,
    /// Changes of the keyring that go on.
    working: Vec<Task<()>>,
}

impl Network {
    pub fn new(
        folders: Vec<PathBuf>,
        storage: Storage,
        secrets: Arc<dyn Secrets>,
        proxy: Proxy,
        context: &Context,
    ) -> Self {
        Self {
            sites: storage.load(SITES),
            plugin_folder: folders.first().cloned(),
            storage,
            secrets,
            loading: Some(Task::start(context, move || Ok(load(&folders)))),
            plugins: Vec::new(),
            failed: Vec::new(),
            sessions: Vec::new(),
            proxy,
            proxy_password: None,
            is_password_new: false,
            working: Vec::new(),
        }
    }

    /// Returns what went wrong with passwords.
    pub fn poll(&mut self) -> Vec<VfsError> {
        if let Some(result) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            (self.plugins, self.failed) = result.unwrap_or_default();
            for (path, error) in &self.failed {
                log::warn!("{}: {error}", path.display());
            }
        }
        let mut errors = Vec::new();
        self.working.retain(|task| match task.poll() {
            Some(Err(error)) => {
                errors.push(error);
                false
            }
            result => result.is_none(),
        });
        errors
    }

    pub fn is_idle(&self) -> bool {
        self.loading.is_none() && self.working.is_empty()
    }

    pub fn plugin(&self, id: &str) -> Option<&Arc<LoadedPlugin>> {
        self.plugins.iter().find(|plugin| plugin.manifest.id == id)
    }

    pub fn session(&self, site: u64) -> Option<&Session> {
        self.sessions.iter().find(|session| session.site.id == site)
    }

    /// Whether there is anything to show about servers.
    pub fn is_available(&self) -> bool {
        !self.plugins.is_empty() || !self.sites.is_empty()
    }

    /// Connects in the background. Without a secret the kept one is used.
    pub fn connect(
        &self,
        site: &Site,
        secret: Option<Secret>,
        context: &Context,
    ) -> Option<Connecting> {
        let plugin = self.plugin(&site.plugin)?.clone();
        let is_proxy_used = plugin.manifest.uses_proxy && !site.without_proxy;
        let proxy = Some(&self.proxy).filter(|proxy| is_proxy_used && proxy.is_on());
        let proxy = proxy.map(|proxy| (proxy.clone(), self.proxy_password.clone()));
        let (site, secrets) = (site.clone(), self.secrets.clone());
        let (sender, questions) = channel();
        let user = Window {
            questions: Mutex::new(sender),
            context: context.clone(),
        };
        let work = Task::start(context, move || {
            let secret = match secret {
                Some(secret) => secret,
                None if site.has_secret => {
                    let text = secrets.load(site.id)?.unwrap_or_default();
                    serde_json::from_str(&text).unwrap_or_default()
                }
                None => Secret::new(),
            };
            let mut values = site.values;
            values.extend(secret.clone());
            if let Some((proxy, password)) = proxy {
                let password = match password {
                    None if proxy.has_password => secrets.load(PROXY)?,
                    password => password,
                };
                let address = proxy.address(&password.unwrap_or_default());
                values.insert(keys::PROXY.into(), address);
            }
            let fs = plugin.connect(&ConnectRequest { values }, &user)?;
            Ok(Connected { fs, secret })
        });
        Some(Connecting { work, questions })
    }

    /// Uses another password for the proxy server from now on.
    pub fn set_proxy_password(&mut self, password: String) {
        self.proxy_password = Some(password);
        self.is_password_new = true;
    }

    /// Lets the system keep the password for the proxy server, once it is complete.
    pub fn keep_proxy_password(&mut self, context: &Context) {
        if !std::mem::take(&mut self.is_password_new) {
            return;
        }
        let secrets = self.secrets.clone();
        let password = self.proxy_password.clone().unwrap_or_default();
        self.working.push(Task::start(context, move || {
            if password.is_empty() {
                secrets.remove(PROXY)
            } else {
                secrets.save(PROXY, "Ferro Commander: proxy", &password)
            }
        }));
    }

    /// Adds a session, in place of an older one with the same site.
    pub fn add(&mut self, session: Session) {
        self.sessions.retain(|old| old.site.id != session.site.id);
        self.sessions.push(session);
    }

    /// Ends a session. Jobs that use it still finish.
    pub fn disconnect(&mut self, site: u64) -> Option<Session> {
        let index = self.sessions.iter().position(|s| s.site.id == site)?;
        Some(self.sessions.remove(index))
    }

    /// Keeps a site, and its secret if the site says so.
    pub fn save(
        &mut self,
        site: Site,
        secret: Option<Secret>,
        context: &Context,
    ) -> std::io::Result<()> {
        let old = self.sites.iter_mut().find(|old| old.id == site.id);
        let had_secret = old.as_ref().is_some_and(|old| old.has_secret);
        let (secrets, id, name) = (self.secrets.clone(), site.id, site.title());
        if let Some(secret) = secret.filter(|_| site.has_secret) {
            self.working.push(Task::start(context, move || {
                let text = serde_json::to_string(&secret);
                let text = text.map_err(|error| VfsError::other(error.to_string()))?;
                secrets.save(id, &format!("Ferro Commander: {name}"), &text)
            }));
        } else if had_secret && !site.has_secret {
            self.working
                .push(Task::start(context, move || secrets.remove(id)));
        }
        if let Some(session) = self.sessions.iter_mut().find(|s| s.site.id == id) {
            session.site = site.clone();
        }
        match old {
            Some(old) => *old = site,
            None => self.sites.push(site),
        }
        self.storage.save(SITES, &self.sites)
    }

    pub fn forget(&mut self, site: u64, context: &Context) -> std::io::Result<()> {
        let is_kept = |old: &Site| old.id == site && old.has_secret;
        if self.sites.iter().any(is_kept) {
            let secrets = self.secrets.clone();
            self.working
                .push(Task::start(context, move || secrets.remove(site)));
        }
        self.sites.retain(|old| old.id != site);
        self.storage.save(SITES, &self.sites)
    }

    /// A place on a connected server that the user typed.
    pub fn find(&self, address: &str) -> Option<Location> {
        self.sessions.iter().find_map(|session| {
            let rest = address.strip_prefix(&session.fs.label())?;
            (rest.is_empty() || rest.starts_with('/'))
                .then(|| Location::new(session.fs.clone(), VPath::new(rest)))
        })
    }

    /// Fills the form from an address like `ftp://user@files.example/pub`.
    pub fn parse(&self, address: &str) -> Option<(Site, Secret)> {
        self.plugins
            .iter()
            .find_map(|plugin| parse(&plugin.manifest, address.trim()))
    }
}

fn load(folders: &[PathBuf]) -> Loaded {
    let (mut plugins, mut failed) = Loaded::default();
    for folder in folders {
        // SAFETY: the folders belong to the program or to the user, who could
        // as well replace the program itself.
        let (loaded, not_loaded) = unsafe { ferro_plugin::host::load_folder(folder) };
        for plugin in loaded {
            let is_same = |old: &Arc<LoadedPlugin>| old.manifest.id == plugin.manifest.id;
            // The first folder is that of the user.
            if !plugins.iter().any(is_same) {
                plugins.push(plugin);
            }
        }
        failed.extend(not_loaded);
    }
    plugins.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    (plugins, failed)
}

fn parse(manifest: &Manifest, address: &str) -> Option<(Site, Secret)> {
    // The way Windows writes it.
    let unc = address
        .strip_prefix(r"\\")
        .map(|rest| format!("smb://{}", rest.replace('\\', "/")));
    let address = unc.as_deref().unwrap_or(address);
    let (scheme, rest) = address.split_once("://")?;
    let is_known = |known: &String| known.eq_ignore_ascii_case(scheme);
    let known = manifest.schemes.iter().position(is_known)?;
    let (server, path) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    let (login, server) = match server.rsplit_once('@') {
        Some((login, server)) => (login, server),
        None => ("", server),
    };
    let (user, password) = login.split_once(':').unwrap_or((login, ""));
    // An IPv6 address has colons of its own, and stands in brackets.
    let (host, port) = match server.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, port),
        _ => (server, ""),
    };

    let host = match known {
        0 => host.trim_matches(['[', ']']).to_owned(),
        // The plugin has to know if it is not the usual one, such as `http://`.
        _ if host.is_empty() => String::new(),
        _ => format!("{}://{host}", manifest.schemes[known]),
    };
    let mut site = Site::new(manifest);
    let mut secret = Secret::new();
    let parts = [
        (keys::HOST, host),
        (keys::PORT, port.to_owned()),
        (keys::USER, decode(user)),
        (keys::PASSWORD, decode(password)),
        (keys::PATH, decode(path)),
    ];
    for (key, value) in parts {
        let Some(field) = manifest.fields.iter().find(|field| field.key == key) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        if field.kind == FieldKind::Password {
            secret.insert(key.to_owned(), value);
        } else {
            site.values.insert(key.to_owned(), value);
        }
    }
    Some((site, secret))
}

/// Turns `%20` into a space, and so on.
fn decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
        let byte = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match byte {
            Some(byte) if *first == b'%' => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_plugin::{Field, Text};

    fn manifest() -> Manifest {
        let field = |key: &str, kind| Field::new(key, Text::new(key), kind);
        Manifest {
            id: "smb".into(),
            name: Text::new("Test"),
            version: "1".into(),
            schemes: vec!["smb".into(), "smbs".into()],
            fields: vec![
                field(keys::HOST, FieldKind::Text),
                field(keys::PORT, FieldKind::Number).default_value("445"),
                field(keys::USER, FieldKind::Text),
                field(keys::PASSWORD, FieldKind::Password),
                field(keys::PATH, FieldKind::Text),
            ],
            asks_for_password: false,
            uses_proxy: false,
        }
    }

    fn values(address: &str) -> Option<String> {
        let (site, secret) = parse(&manifest(), address)?;
        let all = site.values.iter().chain(&secret);
        let all: Vec<_> = all.map(|(key, value)| format!("{key}={value}")).collect();
        Some(all.join(" "))
    }

    #[test]
    fn addresses_fill_the_form() {
        let cases = [
            ("smb://nas.example", "host=nas.example port=445"),
            (
                "SMB://me:p%40ss@nas.example:1445/a%20b/c",
                "host=nas.example path=/a b/c port=1445 user=me password=p@ss",
            ),
            ("smb://[2001:db8::1]", "host=2001:db8::1 port=445"),
            ("smb://[2001:db8::1]:7", "host=2001:db8::1 port=7"),
            (
                r"\\nas.example\share\x",
                "host=nas.example path=/share/x port=445",
            ),
            (
                "SMBS://nas.example:7/a",
                "host=smbs://nas.example path=/a port=7",
            ),
            ("smbs://[2001:db8::1]:7", "host=smbs://[2001:db8::1] port=7"),
        ];
        for (address, expected) in cases {
            assert_eq!(values(address).as_deref(), Some(expected), "{address}");
        }
        for address in ["ftp://nas.example", "/home", "nas.example"] {
            assert_eq!(values(address), None, "{address}");
        }
    }

    #[test]
    fn broken_escapes_stay() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(decode("%E4%B8%AD"), "中");
        assert_eq!(decode("%ff"), "%ff");
        assert_eq!(decode("a%2"), "a%2");
        assert_eq!(decode("%中"), "%中");
    }

    #[test]
    fn passwords_are_no_part_of_a_site() {
        let (site, secret) = parse(&manifest(), "smb://me:geheim@nas.example").unwrap();
        assert!(!serde_json::to_string(&site).unwrap().contains("geheim"));
        assert_eq!(secret["password"], "geheim");
        assert_eq!(site.title(), "me@nas.example");
    }
}
