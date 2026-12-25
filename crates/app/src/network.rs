//! Servers: plugins that know how to talk to them, saved addresses, and open
//! connections.

use crate::{
    background::Task,
    i18n::t,
    keeping::Keeping,
    plugins::{Done, Files},
    questions::{Asked, Asker, Waiting},
    secrets::Secrets,
    settings::{Proxy, Storage},
};
use egui::Context;
use ferro_core::Location;
use ferro_plugin::{Choice, ConnectRequest, Field, FieldKind, Manifest, host::LoadedPlugin, keys};
use ferro_vfs::{Result, VPath, Vfs, VfsError};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Weak,
        mpsc::{Receiver, channel},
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

    /// What to call it if the plugin has a server or a folder.
    fn title(&self) -> String {
        let value = |key: &str| self.values.get(key).map_or("", String::as_str);
        let host = value(keys::HOST);
        let host = host.split_once("://").map_or(host, |(_, host)| host);
        // Services do not need the name of a server.
        let host = match host {
            "" => value(keys::PATH).trim_matches('/'),
            host => host,
        };
        match (self.name.trim(), host, value(keys::USER)) {
            ("", "", _) => t().network.to_owned(),
            ("", host, "") => host.to_owned(),
            ("", host, user) => format!("{user}@{host}"),
            (name, ..) => name.to_owned(),
        }
    }
}

pub use crate::keeping::Secret;

pub struct Session {
    pub site: Site,
    pub fs: Arc<dyn Vfs>,
    /// Its secret, for as long as the plugin may change it.
    pub keeping: Arc<Keeping>,
}

impl Session {
    pub fn home(&self) -> Location {
        Location::new(self.fs.clone(), self.fs.home())
    }
}

/// A connection that has just been made.
pub struct Connected {
    pub fs: Arc<dyn Vfs>,
    pub keeping: Arc<Keeping>,
}

/// A connection that is being made. Dropping it leaves questions unanswered, which
/// ends the attempt.
pub struct Connecting {
    work: Task<Connected>,
    questions: Receiver<Asked>,
    pages: Receiver<Waiting>,
    /// The secret, without answers to questions.
    pub keeping: Arc<Keeping>,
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

    /// The next page that belongs into the browser.
    pub fn page(&self) -> Option<Waiting> {
        self.pages.try_recv().ok()
    }
}

pub struct Network {
    storage: Storage,
    secrets: Arc<dyn Secrets>,
    /// Those that connect to servers, and can be used.
    pub plugins: Vec<Arc<LoadedPlugin>>,
    pub files: Files,
    pub sites: Vec<Site>,
    pub sessions: Vec<Session>,
    /// Everything that may still write into the keyring, which jobs can do longer than
    /// there is a session.
    keepings: Vec<(u64, Weak<Keeping>)>,
    pub proxy: Proxy,
    /// The password for it, if it was typed since the program was started.
    pub proxy_password: Option<String>,
    /// Whether the keyring does not know it yet.
    is_password_new: bool,
    /// Changes of the keyring that go on.
    working: Vec<Task<()>>,
}

impl Network {
    pub fn new(files: Files, storage: Storage, secrets: Arc<dyn Secrets>, proxy: Proxy) -> Self {
        Self {
            sites: storage.load(SITES),
            storage,
            secrets,
            plugins: Vec::new(),
            files,
            sessions: Vec::new(),
            keepings: Vec::new(),
            proxy,
            proxy_password: None,
            is_password_new: false,
            working: Vec::new(),
        }
    }

    /// Returns what went wrong with passwords.
    pub fn poll(&mut self) -> Vec<VfsError> {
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

    /// What has been done with plugins.
    pub fn poll_plugins(&mut self, context: &Context) -> Option<Done> {
        let done = self.files.poll(context)?;
        if matches!(done, Done::Found) {
            self.plugins = self.files.loaded();
            self.plugins
                .retain(|plugin| !plugin.manifest.schemes.is_empty());
        }
        Some(done)
    }

    pub fn is_idle(&self) -> bool {
        !self.files.is_busy() && self.working.is_empty()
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
        let keeping = Arc::new(Keeping::new(site.id, secrets.clone()));
        let (sender, questions) = channel();
        let mut user = Asker::new(sender, context);
        let pages = user.with_browser(keeping.clone());
        let kept = keeping.clone();
        let work = Task::start(context, move || {
            let secret = if let Some(secret) = secret {
                keeping.start(secret.clone());
                secret
            } else if site.has_secret {
                keeping.load(site.title())?
            } else {
                Secret::new()
            };
            let mut values = site.values;
            values.extend(secret);
            if let Some((proxy, password)) = proxy {
                let password = match password {
                    None if proxy.has_password => secrets.load(PROXY)?,
                    password => password,
                };
                let address = proxy.address(&password.unwrap_or_default());
                values.insert(keys::PROXY.into(), address);
            }
            let fs = plugin.connect(&ConnectRequest { values }, &user)?;
            Ok(Connected { fs, keeping })
        });
        Some(Connecting {
            work,
            questions,
            pages,
            keeping: kept,
        })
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
        self.keepings
            .retain(|(_, keeping)| keeping.strong_count() > 0);
        let keeping = Arc::downgrade(&session.keeping);
        self.keepings.push((session.site.id, keeping));
        self.sessions.push(session);
    }

    /// Ends a session. Jobs that use it still finish.
    pub fn disconnect(&mut self, site: u64) -> Option<Session> {
        let index = self.sessions.iter().position(|s| s.site.id == site)?;
        Some(self.sessions.remove(index))
    }

    /// Takes a secret out of the keyring, and lets nothing put it there again.
    fn remove_secret(&mut self, site: u64, context: &Context) {
        let keepings = self.keepings.iter().filter(|(id, _)| *id == site);
        let keepings: Vec<_> = keepings.filter_map(|(_, one)| one.upgrade()).collect();
        let secrets = self.secrets.clone();
        self.working.push(Task::start(context, move || {
            keepings.iter().for_each(|keeping| keeping.stop());
            secrets.remove(site)
        }));
    }

    /// Keeps a site, and its secret if the site says so. Without a new one that is the
    /// one of the session.
    pub fn save(
        &mut self,
        site: Site,
        secret: Option<Secret>,
        context: &Context,
    ) -> std::io::Result<()> {
        let old = self.sites.iter_mut().find(|old| old.id == site.id);
        let had_secret = old.as_ref().is_some_and(|old| old.has_secret);
        let is_removed = had_secret && !site.has_secret;
        let session = self.sessions.iter_mut().find(|s| s.site.id == site.id);
        if site.has_secret {
            let keeping = match &session {
                Some(session) => session.keeping.clone(),
                None => Arc::new(Keeping::new(site.id, self.secrets.clone())),
            };
            let name = site.title();
            self.working
                .push(Task::start(context, move || keeping.save(name, secret)));
        }
        if let Some(session) = session {
            session.site = site.clone();
        }
        let id = site.id;
        match old {
            Some(old) => *old = site,
            None => self.sites.push(site),
        }
        if is_removed {
            self.remove_secret(id, context);
        }
        self.storage.save(SITES, &self.sites)
    }

    pub fn forget(&mut self, site: u64, context: &Context) -> std::io::Result<()> {
        let is_kept = |old: &Site| old.id == site && old.has_secret;
        if self.sites.iter().any(is_kept) {
            self.remove_secret(site, context);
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

    /// The number of the connected server that addresses call so.
    pub fn site_of(&self, server: &str) -> Option<u64> {
        let mut sessions = self.sessions.iter();
        let session = sessions.find(|session| session.fs.label() == server)?;
        Some(session.site.id)
    }

    /// The saved server with a number.
    pub fn site(&self, id: Option<u64>) -> Option<Site> {
        let is_it = |site: &&Site| Some(site.id) == id;
        self.sites.iter().find(is_it).cloned()
    }

    /// What to call a connection.
    pub fn title(&self, site: &Site) -> String {
        let plugin = self.plugin(&site.plugin);
        title(site, plugin.map(|plugin| &plugin.manifest))
    }

    /// Fills the form from an address like `ftp://user@files.example/pub`. If several
    /// plugins know such addresses, it is for the `preferred` one, or the one that
    /// thinks of them first.
    pub fn parse(&self, address: &str, preferred: Option<&str>) -> Option<(Site, Secret)> {
        let manifests = self.plugins.iter().map(|plugin| &plugin.manifest);
        parse_with(manifests, address.trim(), preferred)
    }
}

/// The field that has this choice, and the choice.
fn choice<'a>(manifest: &'a Manifest, value: &str) -> Option<(&'a Field, &'a Choice)> {
    manifest.fields.iter().find_map(|field| {
        let FieldKind::Choice { options } = &field.kind else {
            return None;
        };
        let mut options = options.iter();
        Some((field, options.find(|option| option.value == value)?))
    })
}

/// What to call a connection.
fn title(site: &Site, manifest: Option<&Manifest>) -> String {
    let has_name = !site.name.trim().is_empty();
    let has_host = |manifest: &&Manifest| {
        let mut fields = manifest.fields.iter();
        fields.any(|field| field.key == keys::HOST)
    };
    let Some(manifest) = manifest.filter(|it| !has_name && !has_host(it)) else {
        return site.title();
    };
    // Some plugins are for one or more services, which everybody knows by their names.
    let mut schemes = manifest.schemes.iter();
    let service = schemes.find_map(|scheme| {
        let (field, choice) = choice(manifest, scheme)?;
        (site.values.get(&field.key) == Some(scheme)).then_some(&choice.label)
    });
    let service = service.unwrap_or(&manifest.name).get(t().code);
    let path = site.values.get(keys::PATH).map_or("", String::as_str);
    match path.trim().trim_matches('/') {
        "" => service.to_owned(),
        path => format!("{service}/{path}"),
    }
}

fn parse_with<'a>(
    manifests: impl Iterator<Item = &'a Manifest>,
    address: &str,
    preferred: Option<&str>,
) -> Option<(Site, Secret)> {
    // The way Windows writes it.
    let unc = address
        .strip_prefix(r"\\")
        .map(|rest| format!("smb://{}", rest.replace('\\', "/")));
    let address = unc.as_deref().unwrap_or(address);
    // One slash is enough where there is no server.
    let parts = address.split_once("://");
    let (scheme, rest) = parts.or_else(|| address.split_once(":/"))?;
    let is_known = |known: &String| known.eq_ignore_ascii_case(scheme);
    let known = manifests.filter_map(|manifest| {
        let position = manifest.schemes.iter().position(is_known)?;
        Some((manifest, position))
    });
    let (manifest, known) = known.min_by_key(|(manifest, position)| {
        let is_preferred = preferred == Some(&*manifest.id);
        (!is_preferred, *position)
    })?;
    let scheme = &manifest.schemes[known];
    let mut site = Site::new(manifest);
    if !manifest.fields.iter().any(|field| field.key == keys::HOST) {
        // The scheme can be one of several services that the plugin has.
        if let Some((field, _)) = choice(manifest, scheme) {
            site.values.insert(field.key.clone(), scheme.clone());
        }
        if manifest.fields.iter().any(|field| field.key == keys::PATH) {
            let path = decode(rest.trim_matches('/'));
            site.values.insert(keys::PATH.to_owned(), path);
        }
        return Some((site, Secret::new()));
    }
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
        _ => format!("{scheme}://{host}"),
    };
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
    use ferro_plugin::Text;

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
            ..Manifest::default()
        }
    }

    fn values(address: &str) -> Option<String> {
        let (site, secret) = parse_with([&manifest()].into_iter(), address, None)?;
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
    fn addresses_are_for_the_plugin_that_fits_best() {
        let with = |id: &str, schemes: &[&str]| Manifest {
            id: id.into(),
            schemes: schemes.iter().map(|scheme| scheme.to_string()).collect(),
            ..manifest()
        };
        let all = [
            with("s3", &["s3+https", "s3", "https"]),
            with("webdav", &["https", "http"]),
        ];
        let found = |address, preferred| {
            let (site, _) = parse_with(all.iter(), address, preferred).unwrap();
            (site.plugin.clone(), site.values[keys::HOST].clone())
        };
        let is = |plugin: &str, host: &str| (plugin.to_owned(), host.to_owned());
        let address = "https://files.example/x";
        assert_eq!(found(address, None), is("webdav", "files.example"));
        assert_eq!(found(address, Some("ftp")), is("webdav", "files.example"));
        assert_eq!(
            found(address, Some("s3")),
            is("s3", "https://files.example")
        );
        assert_eq!(
            found("s3://bucket/x", Some("webdav")),
            is("s3", "s3://bucket")
        );
    }

    #[test]
    fn titles_tell_where_it_leads() {
        let mut site = Site::new(&manifest());
        let title = |values: &[(&str, &str)], site: &mut Site| {
            site.values = values
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            site.title()
        };
        assert_eq!(title(&[], &mut site), t().network);
        let host = (keys::HOST, "https://files.example");
        assert_eq!(
            title(&[host, (keys::PATH, "/x")], &mut site),
            "files.example"
        );
        let user = (keys::USER, "me");
        assert_eq!(title(&[host, user], &mut site), "me@files.example");
        assert_eq!(title(&[(keys::PATH, "/bucket/x/")], &mut site), "bucket/x");
        site.name = "Mine".into();
        assert_eq!(title(&[host], &mut site), "Mine");
    }

    #[test]
    fn services_need_no_server() {
        let option = |value: &str, label: &str| Choice::new(value, Text::new(label));
        let options = vec![option("one", "First"), option("two", "Second")];
        let kind = FieldKind::Choice { options };
        let manifest = Manifest {
            schemes: vec!["one".into(), "two".into()],
            fields: vec![
                Field::new("service", Text::default(), kind).default_value("one"),
                Field::new(keys::PATH, Text::default(), FieldKind::Text),
            ],
            ..manifest()
        };
        let named = |address: &str| {
            let (site, _) = parse_with([&manifest].into_iter(), address, None).unwrap();
            super::title(&site, Some(&manifest))
        };
        for (address, expected) in [
            ("one:/", "First"),
            ("two://", "Second"),
            ("TWO://a%20b/c@d:7/", "Second/a b/c@d:7"),
            ("two:/a b", "Second/a b"),
        ] {
            assert_eq!(named(address), expected, "{address}");
        }
        let mut site = Site::new(&manifest);
        assert_eq!(super::title(&site, Some(&manifest)), "First");
        site.name = "Mine".into();
        assert_eq!(super::title(&site, Some(&manifest)), "Mine");
        assert_eq!(super::title(&Site::default(), None), t().network);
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
        let address = "smb://me:geheim@nas.example";
        let (site, secret) = parse_with([&manifest()].into_iter(), address, None).unwrap();
        assert!(!serde_json::to_string(&site).unwrap().contains("geheim"));
        assert_eq!(secret["password"], "geheim");
        assert_eq!(site.title(), "me@nas.example");
    }
}
