//! Lets the user log in, and remembers that for the next time.
//!
//! rclone asks one question after the other, and the answers lead to further ones. It is
//! told where it was with every answer, so it is possible to go back.

use crate::{
    remote::{Remote, reason},
    text,
};
use ferro_plugin::{
    Choice, Field, FieldKind, Keeper, Page, Question, Text, User,
    vfs::{Result, VfsError},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::time::sleep;

/// Fields of the form.
pub const CLIENT_ID: &str = "client_id";
pub const CLIENT_SECRET: &str = "client_secret";
/// What is kept for the next time.
pub const KEPT: &str = "login";
/// Names in the settings of rclone.
const TYPE: &str = "type";
const TOKEN: &str = "token";
const REFRESH_TOKEN: &str = "refresh_token";
/// The field of a question.
const ANSWER: &str = "answer";
/// How long it may take until rclone knows the page.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Google,
    OneDrive,
    Dropbox,
}

impl Service {
    pub const ALL: [Service; 3] = [Service::Google, Service::OneDrive, Service::Dropbox];

    /// How addresses begin, and the value in the form.
    pub fn scheme(self) -> &'static str {
        match self {
            Service::Google => "gdrive",
            Service::OneDrive => "onedrive",
            Service::Dropbox => "dropbox",
        }
    }

    pub fn name(self) -> Text {
        match self {
            Service::Google => text("Google Drive", "Google 雲端硬碟"),
            Service::OneDrive => text("OneDrive", "OneDrive"),
            Service::Dropbox => text("Dropbox", "Dropbox"),
        }
    }

    /// The name that rclone has for it.
    fn kind(self) -> &'static str {
        match self {
            Service::Google => "drive",
            Service::OneDrive => "onedrive",
            Service::Dropbox => "dropbox",
        }
    }
}

/// An account, as far as the user has to say something about it.
pub struct Account {
    pub service: Service,
    pub client_id: String,
    pub client_secret: String,
}

/// What rclone wants to know, or nothing if the login is complete.
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Step {
    /// To be given back with the answer. Empty in the end.
    state: String,
    option: Option<Asked>,
    /// What was wrong with the last answer.
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Asked {
    name: String,
    #[serde(default)]
    help: String,
    #[serde(default)]
    examples: Option<Vec<Example>>,
    #[serde(default)]
    default_str: String,
    #[serde(default)]
    is_password: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Example {
    value: String,
    #[serde(default)]
    help: String,
}

impl Example {
    fn label(&self) -> &str {
        match &*self.help {
            "" => &self.value,
            help => help,
        }
    }
}

impl Account {
    fn parameters(&self) -> Map<String, Value> {
        let mut parameters = Map::new();
        for (name, value) in [
            (CLIENT_ID, &*self.client_id),
            (CLIENT_SECRET, &self.client_secret),
            // This program does that.
            ("config_auth_no_browser", "true"),
        ] {
            parameters.insert(name.into(), value.into());
        }
        parameters
    }

    /// Goes on with what was kept the last time. Returns whether that is possible.
    pub fn restore(&self, remote: &Remote, kept: &str) -> Result<bool> {
        let Ok(Value::Object(mut settings)) = serde_json::from_str(kept) else {
            return Ok(false);
        };
        if settings.remove(TYPE) != Some(self.service.kind().into()) {
            return Ok(false);
        }
        if let Some(token) = settings.remove(REFRESH_TOKEN) {
            // rclone replaces it before the first use, because it is so old.
            let token = json!({
                "access_token": "none",
                "token_type": "Bearer",
                REFRESH_TOKEN: token,
                "expiry": "2000-01-01T00:00:00Z",
            });
            settings.insert(TOKEN.into(), token.to_string().into());
        }
        settings.extend(self.parameters());
        // It has questions again, but knows all that it needs.
        let options = json!({ "nonInteractive": true });
        let done = remote.set_up(self.service.kind(), &settings, options);
        remote.http.wait(done)?;
        Ok(true)
    }

    /// Answers a question. The first one comes without that.
    fn step(
        &self,
        remote: &Arc<Remote>,
        state: &str,
        answer: &str,
    ) -> impl Future<Output = Result<Step>> + Send + 'static {
        let (remote, kind, parameters) = (remote.clone(), self.service.kind(), self.parameters());
        let options = json!({
            "nonInteractive": true,
            "continue": !state.is_empty(),
            "state": state,
            "result": answer,
        });
        async move {
            let step = remote.set_up(kind, &parameters, options).await?;
            serde_json::from_value(step)
                .map_err(|error| VfsError::other(format!("rclone asks something new: {error}")))
        }
    }

    /// Lets the user log in with the browser, and choose what there is to choose.
    pub fn log_in(&mut self, remote: &Arc<Remote>, user: &dyn User) -> Result<()> {
        let is_unregistered = self.client_id.is_empty() || self.client_secret.is_empty();
        if self.service == Service::Google && is_unregistered {
            self.ask_for_client(user)?;
        }
        let next = |state: &str, answer: &str| remote.http.wait(self.step(remote, state, answer));
        let mut step = next("", "")?;
        // Where the choice between OneDrive and SharePoint was, and the site if it is that.
        let (mut kinds, mut site) = (String::new(), String::new());
        let mut complaint = String::new();
        while !step.state.is_empty() {
            if !step.error.is_empty() {
                complaint = std::mem::take(&mut step.error);
            }
            let Some(asked) = step.option else {
                // It goes back to an earlier question.
                step = next(&step.state, "")?;
                continue;
            };
            let choices = asked.examples.as_deref().unwrap_or_default();
            let answer = match &*asked.name {
                "config_is_local" => {
                    step = self.browser(remote, &step.state, user)?;
                    continue;
                }
                // The user has decided that already.
                "config_shared_client_id" | "config_refresh_token" | "config_drive_ok" => {
                    "true".into()
                }
                // Lists them. If there are none, that was all.
                "config_change_team_drive" => "true".into(),
                "config_team_drive" => choose_drive(user, choices)?,
                "config_type" => {
                    if !complaint.is_empty() && site.is_empty() {
                        return Err(reason(&complaint));
                    }
                    site.clear();
                    kinds.clone_from(&step.state);
                    "onedrive".into()
                }
                "config_driveid" if site.is_empty() => match own_drive(choices) {
                    Some(drive) => drive,
                    None => match choose_library(user, choices, &complaint)? {
                        Library::Drive(drive) => drive,
                        Library::Site(wanted) => {
                            let kind = if wanted.contains("://") {
                                "url"
                            } else {
                                "search"
                            };
                            site = wanted;
                            complaint.clear();
                            step = next(&kinds, kind)?;
                            continue;
                        }
                    },
                },
                "config_site_url" | "config_search_term" => site.clone(),
                name => match choices {
                    [only] => only.value.clone(),
                    [] => ask(user, &asked)?,
                    _ => {
                        let title = match name {
                            "config_site" => text("Which site?", "要用哪個網站？"),
                            "config_driveid" => text("Which library?", "要用哪個文件庫？"),
                            _ => Text::new(&asked.help),
                        };
                        choose(user, title, choices, &[])?
                    }
                },
            };
            step = next(&step.state, &answer)?;
        }
        Ok(())
    }

    /// Google wants to be paid for what the users of a program do.
    fn ask_for_client(&mut self, user: &dyn User) -> Result<()> {
        let [id, secret] = client_fields();
        let answer = user.ask(&Question {
            title: text("Client ID for Google Drive", "Google 雲端硬碟的用戶端 ID"),
            text: text(
                "All users of rclone share one client ID, which is going to be turned off. It \
                 is better to use one of your own. That is free, and this page tells how to get \
                 it. If you leave the fields empty, the shared one is used as long as it works.",
                "所有 rclone 使用者共用一個用戶端 ID，而它即將停用。建議改用自己的用戶端 ID，\
                 可以免費取得，做法請見下面的網頁。欄位留空時使用共用的，直到它失效為止。",
            ),
            detail: "https://rclone.org/drive/#making-your-own-client-id".into(),
            fields: vec![id.default_value(&self.client_id), secret],
            accept: text("Log in", "登入"),
            ..Question::default()
        })?;
        self.client_id = answer.get(CLIENT_ID).trim().to_owned();
        self.client_secret = answer.get(CLIENT_SECRET).trim().to_owned();
        Ok(())
    }

    /// Lets the user log in at the service. rclone waits for the browser to come back.
    fn browser(&self, remote: &Arc<Remote>, state: &str, user: &dyn User) -> Result<Step> {
        let http = &remote.http;
        let going = http.spawn(self.step(remote, state, "true"));
        let until = Instant::now() + PATIENCE;
        let address = http.wait(async {
            while !going.is_finished() && Instant::now() < until {
                let status = remote.order("config/oauthstatus", json!({})).await?;
                if let Some(address) = status["authUrl"].as_str().filter(|it| !it.is_empty()) {
                    return Ok(Some(address.to_owned()));
                }
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, VfsError>(None)
        })?;
        if let Some(address) = address {
            let name = self.service.name();
            let page = Page {
                title: Text::new(&format!("Log in to {}", name.get("en")))
                    .with("zh-TW", &format!("登入 {}", name.get("zh-TW"))),
                text: text(
                    "The page may say that rclone wants to use your files. That is the program \
                     which does it for this one.",
                    "網頁上可能會寫 rclone 要求存取您的檔案。它是替本程式存取檔案的程式。",
                ),
                address,
            };
            if let Err(error) = user.browse(&page, &mut || going.is_finished()) {
                let stop = async {
                    let _ = remote.order("config/oauthstop", json!({})).await;
                    going.await
                };
                let _ = http.wait(stop);
                return Err(error);
            }
        }
        let done = http.wait(going);
        done.map_err(|error| VfsError::other(error.to_string()))?
    }
}

/// The fields for a registration of the user.
pub fn client_fields() -> [Field; 2] {
    [
        Field::new(
            CLIENT_ID,
            text("Client ID of your own", "自己的用戶端 ID"),
            FieldKind::Text,
        ),
        Field::new(
            CLIENT_SECRET,
            text("Client secret", "用戶端密鑰"),
            FieldKind::Password,
        ),
    ]
}

/// Lets the user choose one of several things. `first` are added at the beginning.
fn choose(
    user: &dyn User,
    title: Text,
    choices: &[Example],
    first: &[(&str, Text)],
) -> Result<String> {
    let first = first
        .iter()
        .map(|(value, label)| Choice::new(value, label.clone()));
    let others = choices.iter();
    let others = others.map(|choice| Choice::new(&choice.value, Text::new(choice.label())));
    let options: Vec<_> = first.chain(others).collect();
    let default = options
        .first()
        .map_or("", |option| &option.value)
        .to_owned();
    let kind = FieldKind::Choice { options };
    let field = Field::new(ANSWER, text("Choice", "選擇"), kind).default_value(&default);
    let answer = user.ask(&Question {
        title,
        fields: vec![field],
        ..Question::default()
    })?;
    Ok(answer.get(ANSWER).to_owned())
}

/// Lets the user choose between the own files and the drives that are shared by a group.
fn choose_drive(user: &dyn User, choices: &[Example]) -> Result<String> {
    const MINE: &str = "mine";
    let mine = (MINE, text("My Drive", "我的雲端硬碟"));
    let title = text("Which drive?", "要用哪個雲端硬碟？");
    let drive = choose(user, title, choices, &[mine])?;
    Ok(if drive == MINE { String::new() } else { drive })
}

/// The drive of somebody who has no company. Microsoft may list others beside it, which
/// are of no use for anybody.
fn own_drive(choices: &[Example]) -> Option<String> {
    let is_named = |choice: &&Example| choice.help == "OneDrive (personal)";
    let mut named = choices.iter().filter(is_named);
    match (named.next(), named.next(), choices) {
        (Some(own), None, _) => Some(own.value.clone()),
        (_, _, [only]) if only.help.ends_with("(personal)") => Some(only.value.clone()),
        _ => None,
    }
}

enum Library {
    Drive(String),
    /// The name or address of a site of SharePoint, which has libraries.
    Site(String),
}

/// Lets somebody who works for a company choose between the own files and those of a site.
fn choose_library(user: &dyn User, choices: &[Example], complaint: &str) -> Result<Library> {
    const SITE: &str = "site";
    let options = choices.iter();
    let options = options.map(|choice| Choice::new(&choice.value, Text::new(choice.label())));
    let site = Choice::new(SITE, text("A site of SharePoint", "SharePoint 網站"));
    let options: Vec<_> = options.chain([site]).collect();
    let default = options
        .first()
        .map_or(SITE, |option| &option.value)
        .to_owned();
    let mut note = Text::new(complaint);
    loop {
        let kind = FieldKind::Choice {
            options: options.clone(),
        };
        let label = text(
            "Name or address of the site, for SharePoint",
            "網站名稱或網址（SharePoint 才需要）",
        );
        let answer = user.ask(&Question {
            title: text("Which files?", "要用哪裡的檔案？"),
            text: note,
            fields: vec![
                Field::new(ANSWER, text("Choice", "選擇"), kind).default_value(&default),
                Field::new(SITE, label, FieldKind::Text),
            ],
            ..Question::default()
        })?;
        let site = answer.get(SITE).trim();
        match answer.get(ANSWER) {
            SITE if site.is_empty() => {
                note = text(
                    "The name or the address of the site is missing.",
                    "還沒有填網站名稱或網址。",
                );
            }
            SITE => return Ok(Library::Site(site.to_owned())),
            drive => return Ok(Library::Drive(drive.to_owned())),
        }
    }
}

/// Passes on a question that this program does not know. It is in English.
fn ask(user: &dyn User, asked: &Asked) -> Result<String> {
    let kind = match asked.is_password {
        true => FieldKind::Password,
        false => FieldKind::Text,
    };
    let field = Field::new(ANSWER, text("Answer", "回答"), kind);
    let answer = user.ask(&Question {
        title: text("rclone has a question", "rclone 的問題"),
        text: Text::new(&asked.help),
        fields: vec![field.default_value(&asked.default_str)],
        ..Question::default()
    })?;
    Ok(answer.get(ANSWER).to_owned())
}

/// Keeps the login for the next time. Some services replace it now and then, and rclone
/// tells nobody.
pub struct Keeping {
    keeper: Option<Arc<dyn Keeper>>,
    last: Mutex<String>,
}

impl Keeping {
    pub fn new(user: &dyn User) -> Self {
        Self {
            keeper: user.keeper(),
            last: Mutex::default(),
        }
    }

    /// Keeps the login if it is not the same as before.
    pub async fn update(&self, remote: &Remote) {
        let Some(keeper) = &self.keeper else { return };
        let keep = |settings| {
            let Some(login) = to_keep(settings) else {
                return Ok(());
            };
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            if login != *last {
                keeper.keep(&[(KEPT.to_owned(), login.clone())].into())?;
                *last = login;
            }
            Ok(())
        };
        if let Err(error) = remote.settings().await.and_then(keep) {
            // The user has to log in again the next time.
            log::info!("the login cannot be kept: {error}");
        }
    }
}

/// What has to be known to go on the next time, if there was a login. The form has the
/// rest.
fn to_keep(mut settings: Map<String, Value>) -> Option<String> {
    settings.retain(|name, _| {
        let is_in_form = [CLIENT_ID, CLIENT_SECRET].contains(&&**name);
        !is_in_form && !name.starts_with("config_")
    });
    // The other half of the token is long, and not valid for an hour.
    let mut token: Value = serde_json::from_str(settings.get(TOKEN)?.as_str()?).ok()?;
    if let Value::String(refresh) = token[REFRESH_TOKEN].take()
        && !refresh.is_empty()
    {
        settings.remove(TOKEN);
        settings.insert(REFRESH_TOKEN.into(), refresh.into());
    }
    Some(Value::Object(settings).to_string())
}
