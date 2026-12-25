//! Uses the plugin like the program does, with a real rclone and services that this test
//! plays itself. Run with `scripts/integration-tests.sh`.

mod common;

use common::{Answer, BROKEN, Internet, Request, locked, parameters};
use ferro_plugin::{ConnectRequest, FieldKind, Keeper, Page, Question, User, host::LoadedPlugin};
use ferro_vfs::*;
use md5::{Digest, Md5};
use serde_json::json;
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::TcpStream,
    sync::{Arc, Mutex, MutexGuard},
    thread::sleep,
    time::Duration,
};

type Values = BTreeMap<String, String>;

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_rclone{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap()
}

/// The browser comes back to one address of this computer, whoever waits there.
fn alone() -> MutexGuard<'static, ()> {
    static BUSY: Mutex<()> = Mutex::new(());
    locked(&BUSY)
}

#[derive(Default)]
struct Kept(Mutex<Values>);

impl Keeper for Kept {
    fn keep(&self, secrets: &Values) -> Result<()> {
        locked(&self.0).extend(secrets.clone());
        Ok(())
    }
}

/// What somebody does with the page.
#[derive(Clone, Copy, PartialEq)]
enum Browser {
    LogsIn,
    Refuses,
    Leaves,
}

struct Person {
    browser: Browser,
    /// The answers to questions, by the English title.
    answers: Mutex<VecDeque<(&'static str, Values)>>,
    kept: Arc<Kept>,
    pages: Mutex<Vec<String>>,
}

impl Person {
    fn new(browser: Browser, answers: &[(&'static str, &[(&str, &str)])]) -> Self {
        let answers = answers.iter().map(|(title, values)| {
            let values = values.iter();
            let values = values.map(|(key, value)| (key.to_string(), value.to_string()));
            (*title, values.collect())
        });
        Self {
            browser,
            answers: Mutex::new(answers.collect()),
            kept: Arc::default(),
            pages: Mutex::default(),
        }
    }

    fn is_done(&self) -> bool {
        locked(&self.answers).is_empty()
    }
}

/// Loads a page of this computer. Returns where it leads to, if anywhere.
fn load(address: &str) -> Option<String> {
    let rest = address.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut line = TcpStream::connect(host).unwrap();
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    line.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    line.read_to_string(&mut answer).unwrap();
    let mut lines = answer.lines();
    lines.find_map(|line| Some(line.strip_prefix("Location: ")?.to_owned()))
}

impl User for Person {
    fn ask(&self, question: &Question) -> Result<ferro_plugin::Answer> {
        let answer = locked(&self.answers).pop_front();
        let title = question.title.get("en");
        let Some((expected, mut values)) = answer else {
            panic!("nobody expects {question:?}");
        };
        assert_eq!(title, expected, "{question:?}");
        for field in &question.fields {
            // The form begins with these.
            let value = values.entry(field.key.clone());
            let value = value.or_insert(field.default.clone());
            if let FieldKind::Choice { options } = &field.kind {
                let mut options = options.iter();
                let option = options.find(|option| option.label.get("en") == value);
                if let Some(option) = option {
                    value.clone_from(&option.value);
                }
            }
        }
        Ok(ferro_plugin::Answer { values })
    }

    fn browse(&self, page: &Page, is_done: &mut dyn FnMut() -> bool) -> Result<()> {
        assert!(page.title.get("en").starts_with("Log in to "));
        let login = load(&page.address).unwrap();
        locked(&self.pages).push(login.clone());
        let (_, question) = login.split_once('?').unwrap();
        let question = parameters(question);
        let answer = match self.browser {
            Browser::LogsIn => "code=the-code",
            Browser::Refuses => "error=access_denied",
            Browser::Leaves => return Err(ErrorKind::Cancelled.into()),
        };
        let back = &question["redirect_uri"];
        load(&format!("{back}?{answer}&state={}", question["state"]));
        while !is_done() {
            sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn keeper(&self) -> Option<Arc<dyn Keeper>> {
        Some(self.kept.clone())
    }
}

fn connect(
    internet: &Internet,
    service: &str,
    values: &[(&str, &str)],
    user: &Person,
) -> Result<Arc<dyn Vfs>> {
    let mut request = ConnectRequest::default();
    let common = [("service", service), ("proxy", &internet.address)];
    for (key, value) in common.iter().chain(values) {
        request.values.insert(key.to_string(), value.to_string());
    }
    request.values.extend(locked(&user.kept.0).clone());
    plugin().connect(&request, user)
}

/// Hands out tokens. Every new one has a number, and only the last one is valid.
#[derive(Default)]
struct Tokens(u32);

impl Tokens {
    fn answer(&mut self, request: &Request) -> Answer {
        let asked = parameters(&request.text());
        let is_valid = match &*asked["grant_type"] {
            "authorization_code" => asked["code"] == "the-code",
            _ => asked["refresh_token"] == format!("refresh-{}", self.0),
        };
        if !is_valid {
            return Answer(400, br#"{"error":"invalid_grant"}"#.to_vec());
        }
        self.0 += 1;
        json!({
            "access_token": format!("access-{}", self.0),
            "refresh_token": format!("refresh-{}", self.0),
            "token_type": "Bearer",
            "expires_in": 3600,
        })
        .into()
    }

    fn check(&self, request: &Request) {
        let expected = format!("Bearer access-{}", self.0);
        assert_eq!(request.headers["authorization"], expected);
    }
}

fn names(fs: &dyn Vfs, path: &str) -> Vec<String> {
    let entries = fs.list(&VPath::new(path)).unwrap().into_iter();
    let mut names: Vec<_> = entries.map(|entry| entry.name).collect();
    names.sort();
    names
}

/// Microsoft, with the drives of somebody. `sites` are those of a company.
fn microsoft(drives: &'static [(&str, &str)], mut tokens: Tokens) -> common::Service {
    Box::new(move |request| {
        let Some(path) = request.address.strip_prefix("graph.microsoft.com/v1.0") else {
            return tokens.answer(request);
        };
        tokens.check(request);
        let drive = |(name, kind): &(&str, &str)| json!({ "id": format!("id of {name}"), "name": name, "driveType": kind });
        let item = |id: &str, name: &str| {
            json!({
                "id": id, "name": name, "size": 5,
                "lastModifiedDateTime": "2026-01-02T03:04:05Z",
                "parentReference": { "driveId": id, "driveType": "business" },
            })
        };
        let parts: Vec<_> = path.split('/').skip(1).collect();
        match &parts[..] {
            ["me", "drives"] => {
                json!({ "value": drives.iter().map(drive).collect::<Vec<_>>() }).into()
            }
            ["me", "drive"] => drive(&drives[0]).into(),
            ["sites"] if request.ask("search") == "team" => json!({ "value": [
                { "id": "one", "displayName": "Team", "webUrl": "https://team.example" },
                { "id": "two", "displayName": "Team 2", "webUrl": "https://two.example" },
            ]})
            .into(),
            ["sites"] => json!({ "value": [] }).into(),
            ["sites", "two", "drives"] => {
                json!({ "value": [drive(&("Papers", "business"))] }).into()
            }
            ["drives", id, "root"] => {
                let mut root = item(id, "root");
                root["folder"] = json!({ "childCount": 1 });
                root.into()
            }
            ["drives", id, "items", _, "children"] => {
                let mut file = item("file", &format!("{id}.txt"));
                file["file"] = json!({ "mimeType": "text/plain" });
                json!({ "value": [file] }).into()
            }
            _ => panic!(
                "Microsoft does not know {} {}",
                request.method, request.address
            ),
        }
    })
}

#[test]
#[ignore = "needs rclone"]
fn somebody_logs_in_to_onedrive() {
    let _alone = alone();
    // Only one of these is really there for people.
    let drives = &[
        ("Bundles", "personal"),
        ("OneDrive", "personal"),
        ("Face Crops", "personal"),
    ];
    let internet = Internet::new(microsoft(drives, Tokens::default()));
    let person = Person::new(Browser::LogsIn, &[]);
    let fs = connect(&internet, "onedrive", &[], &person).unwrap();
    assert_eq!(fs.label(), "onedrive:");
    assert_eq!(names(&*fs, "/"), ["id of OneDrive.txt"]);
    assert_eq!(locked(&person.pages).len(), 1);
    drop(fs);

    // The browser is not necessary the next time, and the token is a new one every time.
    let login = locked(&person.kept.0)["login"].clone();
    assert!(
        login.contains("refresh-1") && !login.contains("access"),
        "{login}"
    );
    for number in 2..4 {
        let fs = connect(&internet, "onedrive", &[], &person).unwrap();
        assert_eq!(names(&*fs, "/"), ["id of OneDrive.txt"]);
        let login = locked(&person.kept.0)["login"].clone();
        assert!(login.contains(&format!("refresh-{number}")), "{login}");
    }
    assert_eq!(locked(&person.pages).len(), 1);

    // It is if the service has forgotten everything.
    internet.change(microsoft(drives, Tokens(100)));
    let fs = connect(&internet, "onedrive", &[], &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["id of OneDrive.txt"]);
    assert_eq!(locked(&person.pages).len(), 2);
}

#[test]
#[ignore = "needs rclone"]
fn somebody_who_works_for_a_company_chooses_the_files() {
    let _alone = alone();
    let drives = &[("OneDrive", "business")];
    let internet = Internet::new(microsoft(drives, Tokens::default()));
    let own = [("Which files?", &[][..])];
    let person = Person::new(Browser::LogsIn, &own);
    let fs = connect(&internet, "onedrive", &[], &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["id of OneDrive.txt"]);
    assert!(person.is_done());

    const SITE: (&str, &str) = ("answer", "A site of SharePoint");
    let site: &[(&str, &[(&str, &str)])] = &[
        ("Which files?", &[SITE]),
        ("Which files?", &[SITE, ("site", "nothing")]),
        ("Which files?", &[SITE, ("site", "team")]),
        ("Which site?", &[("answer", "Team 2 (https://two.example)")]),
    ];
    let person = Person::new(Browser::LogsIn, site);
    let fs = connect(&internet, "onedrive", &[], &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["id of Papers.txt"]);
    assert!(person.is_done());
    drop(fs);
    // Nobody asks again.
    let fs = connect(&internet, "onedrive", &[], &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["id of Papers.txt"]);
}

#[test]
#[ignore = "needs rclone"]
fn somebody_does_not_log_in() {
    let _alone = alone();
    let internet = Internet::new(microsoft(&[], Tokens::default()));
    for browser in [Browser::Leaves, Browser::Refuses, Browser::Leaves] {
        let person = Person::new(browser, &[]);
        let error = connect(&internet, "onedrive", &[], &person)
            .map(drop)
            .unwrap_err();
        let expected = match browser {
            Browser::Leaves => ErrorKind::Cancelled,
            _ => ErrorKind::AuthFailed,
        };
        assert_eq!(error.kind, expected, "{error}");
        assert!(locked(&person.kept.0).is_empty());
    }
}

/// Google, with files as it has them: each has a number, and folders are files too.
#[derive(Default)]
struct Google {
    tokens: Tokens,
    files: Vec<Stored>,
    drives: Vec<(&'static str, &'static str)>,
    /// The registration that is necessary, if any.
    client: String,
    /// How often somebody wanted the document. The first time breaks off.
    exports: usize,
}

struct Stored {
    id: String,
    parent: String,
    name: String,
    kind: String,
    time: String,
    data: Vec<u8>,
}

const FOLDER: &str = "application/vnd.google-apps.folder";
const DOCUMENT: &str = "application/vnd.google-apps.document";
const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// What stands between two marks.
fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(before)?;
    Some(rest.split_once(after)?.0)
}

impl Google {
    fn add(&mut self, parent: &str, name: &str, kind: &str, data: &[u8]) -> usize {
        self.files.push(Stored {
            id: format!("number-{}", self.files.len()),
            parent: parent.into(),
            name: name.into(),
            kind: kind.into(),
            time: "2026-01-02T03:04:05.678Z".into(),
            data: data.into(),
        });
        self.files.len() - 1
    }

    fn describe(&self, index: usize) -> serde_json::Value {
        let file = &self.files[index];
        let mut about = json!({
            "id": file.id, "name": file.name, "mimeType": file.kind,
            "modifiedTime": file.time, "parents": [file.parent],
        });
        if file.kind == DOCUMENT {
            about["exportLinks"] = json!({ WORD: "https://www.googleapis.com/exported" });
        } else if file.kind != FOLDER {
            about["size"] = file.data.len().to_string().into();
            // rclone knows by this that it is not a document, and that all has arrived.
            let digest = Md5::digest(&file.data);
            let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            about["md5Checksum"] = digest.into();
        }
        about
    }

    fn list(&self, wanted: &str) -> serde_json::Value {
        let names = wanted.split("name='").skip(1);
        let names: Vec<_> = names
            .filter_map(|name| Some(name.split_once('\'')?.0))
            .collect();
        let parent = between(wanted, "'", "' in parents").unwrap();
        let parent = parent.rsplit('\'').next().unwrap();
        let is_wanted = |file: &Stored| {
            let has_kind = match () {
                () if wanted.contains(&format!("mimeType!='{FOLDER}'")) => file.kind != FOLDER,
                () if wanted.contains(&format!("mimeType='{FOLDER}'")) => file.kind == FOLDER,
                () => true,
            };
            has_kind && file.parent == parent && (names.is_empty() || names.contains(&&*file.name))
        };
        let all = (0..self.files.len()).filter(|index| is_wanted(&self.files[*index]));
        json!({ "files": all.map(|index| self.describe(index)).collect::<Vec<_>>() })
    }

    /// Stores what comes with a description in front.
    fn upload(&mut self, request: &Request, old: Option<usize>) -> Answer {
        let kind = &request.headers["content-type"];
        let (_, mark) = kind.split_once("boundary=").unwrap();
        let body = request.text();
        // Between the marks: the description, the data, and the end. Whatever breaks off
        // is not a file.
        let parts: Vec<_> = body.split(&format!("--{mark}")).collect();
        let [_, about, data, "--\r\n"] = parts[..] else {
            return Answer(400, Vec::new());
        };
        let inside = |part: &str| {
            let (_, inside) = part.split_once("\r\n\r\n").unwrap();
            inside.strip_suffix("\r\n").unwrap().to_owned()
        };
        let about: serde_json::Value = serde_json::from_str(&inside(about)).unwrap();
        let data = inside(data).into_bytes();
        let index = old.unwrap_or_else(|| {
            let parent = about["parents"][0].as_str().unwrap();
            self.add(parent, about["name"].as_str().unwrap(), "text/plain", b"")
        });
        self.files[index].data = data;
        if let Some(time) = about["modifiedTime"].as_str() {
            self.files[index].time = time.into();
        }
        self.describe(index).into()
    }

    fn answer(&mut self, request: &Request) -> Answer {
        if request.address == "oauth2.googleapis.com/token" {
            let asked = parameters(&request.text());
            let client = asked.get("client_id").cloned().unwrap_or_default();
            if !self.client.is_empty() && client != self.client {
                return Answer(401, br#"{"error":"deleted_client"}"#.to_vec());
            }
            return self.tokens.answer(request);
        }
        self.tokens.check(request);
        let path = request.address.strip_prefix("www.googleapis.com/").unwrap();
        if path == "drive/v3/about" {
            let kinds = json!([WORD]);
            return json!({
                "storageQuota": { "limit": "1000", "usage": "400" },
                "exportFormats": { DOCUMENT: kinds },
                "importFormats": {},
            })
            .into();
        }
        if path == "drive/v3/drives" {
            let drive = |(id, name): &(&str, &str)| json!({ "id": id, "name": name });
            return json!({ "drives": self.drives.iter().map(drive).collect::<Vec<_>>() }).into();
        }
        if let Some((_, _)) = self.drives.iter().find(|(id, _)| path.ends_with(id)) {
            return json!({ "id": path.rsplit('/').next(), "name": "Shared" }).into();
        }
        let id = path.rsplit('/').next().unwrap();
        let index = self.files.iter().position(|file| file.id == id);
        match (&*request.method, index) {
            ("GET", _) if path == "drive/v3/files" => self.list(request.ask("q")).into(),
            ("GET", _) if path == "drive/v3/files/root" => json!({ "id": "root" }).into(),
            ("GET", _) if path == "exported" => {
                self.exports += 1;
                let status = if self.exports == 1 { BROKEN } else { 200 };
                Answer(status, b"exported".to_vec())
            }
            ("GET", Some(index)) if request.ask("alt") == "media" => {
                Answer(200, self.files[index].data.clone())
            }
            ("GET", Some(index)) => self.describe(index).into(),
            ("POST", _) if path == "upload/drive/v3/files" => self.upload(request, None),
            ("PATCH", Some(index)) if path.starts_with("upload/") => {
                self.upload(request, Some(index))
            }
            ("POST", _) if path == "drive/v3/files" => {
                let about: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
                let parent = about["parents"][0].as_str().unwrap().to_owned();
                let index = self.add(&parent, about["name"].as_str().unwrap(), FOLDER, b"");
                self.describe(index).into()
            }
            ("PATCH", Some(index)) => {
                let about: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
                if about["trashed"] == true {
                    self.files[index].parent = "trash".into();
                }
                if let Some(name) = about["name"].as_str() {
                    self.files[index].name = name.into();
                }
                if let Some(parent) = request.question.get("addParents") {
                    self.files[index].parent = parent.clone();
                }
                self.describe(index).into()
            }
            _ => panic!("Google does not know {} {path}", request.method),
        }
    }
}

fn google(mut google: Google) -> common::Service {
    Box::new(move |request| google.answer(request))
}

const CLIENT: (&str, &[(&str, &str)]) = (
    "Client ID for Google Drive",
    &[("client_id", "mine"), ("client_secret", "secret")],
);

#[test]
#[ignore = "needs rclone"]
fn somebody_uses_google_drive() {
    let _alone = alone();
    let mut there = Google::default();
    there.add("root", "report", DOCUMENT, b"");
    // Google does not mind.
    there.add("root", "same.txt", "text/plain", b"one");
    there.add("root", "same.txt", "text/plain", b"three");
    let internet = Internet::new(google(there));
    let person = Person::new(Browser::LogsIn, &[("Client ID for Google Drive", &[])]);
    let fs = connect(&internet, "gdrive", &[], &person).unwrap();
    assert!(person.is_done());
    assert_eq!(names(&*fs, "/"), ["report.docx", "same.txt"]);
    let space = fs.space(&VPath::root()).unwrap();
    assert_eq!((space.total, space.free), (1000, 600));
    let read = |path: &str, offset| {
        let mut data = String::new();
        let mut stream = fs.open_read(&VPath::new(path), offset).unwrap();
        stream.read_to_string(&mut data).unwrap();
        data
    };
    let mut broken = fs.open_read(&VPath::new("/report.docx"), 0).unwrap();
    let error = std::io::copy(&mut broken, &mut std::io::sink()).unwrap_err();
    assert!(error.to_string().contains("EOF"), "{error}");
    assert_eq!(read("/report.docx", 0), "exported");
    assert_eq!(read("/report.docx", 2), "ported");
    // What the list says fits what the file contains.
    let same = fs.list(&VPath::root()).unwrap();
    let same = same.iter().find(|entry| entry.name == "same.txt").unwrap();
    assert_eq!(same.size, read("/same.txt", 0).len() as u64);

    fs.create_dir(&VPath::new("/new")).unwrap();
    let write = |path: &str, mode, data: &[u8]| {
        let options = WriteOptions {
            meta: MetaChange {
                modified: Some(1_234_567_890_000),
                ..MetaChange::default()
            },
            ..WriteOptions::new(mode)
        };
        let mut stream = fs.open_write(&VPath::new(path), &options)?;
        stream.write_all(data)?;
        stream.finish()
    };
    write("/new/a.txt", WriteMode::CreateNew, b"a").unwrap();
    let error = write("/new/a.txt", WriteMode::CreateNew, b"b").unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists);
    let error = write("/new", WriteMode::Overwrite, b"b").unwrap_err();
    assert_eq!(error.kind, ErrorKind::IsADirectory);
    write("/new/a.txt", WriteMode::Overwrite, b"bcd").unwrap();
    let entry = fs.stat(&VPath::new("/new/a.txt")).unwrap();
    assert_eq!((entry.size, entry.modified), (3, Some(1_234_567_890_000)));
    fs.rename(&VPath::new("/new"), &VPath::new("/other"), false)
        .unwrap();
    fs.create_dir(&VPath::new("/new")).unwrap();
    assert_eq!(names(&*fs, "/new"), [""; 0]);
    assert_eq!(read("/other/a.txt", 0), "bcd");
    let error = fs.remove_dir(&VPath::new("/other")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotEmpty);
    fs.remove_file(&VPath::new("/other/a.txt")).unwrap();
    fs.remove_dir(&VPath::new("/other")).unwrap();
    assert_eq!(names(&*fs, "/"), ["new", "report.docx", "same.txt"]);
}

#[test]
#[ignore = "needs rclone"]
fn google_drive_can_need_a_registration_of_the_user() {
    let _alone = alone();
    let mut there = Google {
        client: "mine".into(),
        drives: vec![("shared-1", "Friends"), ("shared-2", "Family")],
        ..Google::default()
    };
    there.add("shared-2", "photo.jpg", "image/jpeg", b"");
    let internet = Internet::new(google(there));
    let drive = ("Which drive?", &[("answer", "Family")][..]);
    let person = Person::new(Browser::LogsIn, &[CLIENT, drive]);
    let fs = connect(&internet, "gdrive", &[], &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["photo.jpg"]);
    // Nobody knows how much space there is.
    assert_eq!(
        fs.space(&VPath::root()).unwrap_err().kind,
        ErrorKind::Unsupported
    );
    drop(fs);
    let client = CLIENT.1;
    let fs = connect(&internet, "gdrive", client, &person).unwrap();
    assert_eq!(names(&*fs, "/"), ["photo.jpg"]);
    drop(fs);
    // The one of rclone has been turned off meanwhile, so the login is not worth anything.
    let mine = ("Which drive?", &[][..]);
    locked(&person.answers).extend([CLIENT, mine].map(|(title, values)| {
        let values = values.iter();
        let values = values.map(|(key, value): &(&str, &str)| (key.to_string(), value.to_string()));
        (title, values.collect())
    }));
    let fs = connect(&internet, "gdrive", &[], &person).unwrap();
    assert!(person.is_done());
    assert_eq!(names(&*fs, "/"), [""; 0]);
}

#[test]
#[ignore = "needs rclone"]
fn somebody_uses_dropbox() {
    let _alone = alone();
    let mut tokens = Tokens::default();
    let internet = Internet::new(Box::new(move |request| {
        if request.address.ends_with("/oauth2/token") {
            return tokens.answer(request);
        }
        tokens.check(request);
        match &*request.address {
            "api.dropboxapi.com/2/files/list_folder" => json!({
                "cursor": "x", "has_more": false,
                "entries": [
                    { ".tag": "folder", "name": "Old", "path_display": "/Old",
                      "path_lower": "/old", "id": "id:1" },
                    { ".tag": "file", "name": "a.txt", "path_display": "/a.txt",
                      "path_lower": "/a.txt", "id": "id:2", "size": 3, "rev": "123456789",
                      "is_downloadable": true,
                      "client_modified": "2026-01-02T03:04:05Z",
                      "server_modified": "2026-01-02T03:04:05Z" },
                ],
            })
            .into(),
            other => panic!("Dropbox does not know {other}: {}", request.text()),
        }
    }));
    let person = Person::new(Browser::LogsIn, &[]);
    let fs = connect(&internet, "dropbox", &[], &person).unwrap();
    let mut entries = fs.list(&VPath::root()).unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let times: Vec<_> = entries.iter().map(|it| (&*it.name, it.modified)).collect();
    // Dropbox does not know when a folder was changed, and rclone would say now.
    assert_eq!(times, [("Old", None), ("a.txt", Some(1_767_323_045_000))]);
}
