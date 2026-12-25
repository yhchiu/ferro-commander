//! What the services do, as far as the tests need it.

use super::{Answer, BROKEN, Request, Service, parameters};
use md5::{Digest, Md5};
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpStream,
};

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

/// Logs in like somebody with a browser, or refuses. Returns the page of the service.
pub fn log_in(page: &str, is_willing: bool) -> String {
    let login = load(page).unwrap();
    let (_, question) = login.split_once('?').unwrap();
    let question = parameters(question);
    let answer = match is_willing {
        true => "code=the-code",
        false => "error=access_denied",
    };
    let back = &question["redirect_uri"];
    load(&format!("{back}?{answer}&state={}", question["state"]));
    login
}

/// Hands out tokens. Every new one has a number, and only the last one is valid.
#[derive(Default)]
pub struct Tokens(pub u32);

impl Tokens {
    pub fn answer(&mut self, request: &Request) -> Answer {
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

    pub fn check(&self, request: &Request) {
        let expected = format!("Bearer access-{}", self.0);
        assert_eq!(request.headers["authorization"], expected);
    }
}

/// Microsoft, with the drives of somebody. `sites` are those of a company.
pub fn microsoft(drives: &'static [(&str, &str)], mut tokens: Tokens) -> Service {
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

/// Google, with files as it has them: each has a number, and folders are files too.
#[derive(Default)]
pub struct Google {
    pub tokens: Tokens,
    pub files: Vec<Stored>,
    pub drives: Vec<(&'static str, &'static str)>,
    /// The registration that is necessary, if any.
    pub client: String,
    /// How often somebody wanted the document. The first time breaks off.
    pub exports: usize,
}

pub struct Stored {
    id: String,
    parent: String,
    name: String,
    kind: String,
    time: String,
    data: Vec<u8>,
}

pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const DOCUMENT: &str = "application/vnd.google-apps.document";
const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// What stands between two marks.
fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(before)?;
    Some(rest.split_once(after)?.0)
}

impl Google {
    pub fn add(&mut self, parent: &str, name: &str, kind: &str, data: &[u8]) -> usize {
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

    pub fn answer(&mut self, request: &Request) -> Answer {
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

pub fn google(mut google: Google) -> Service {
    Box::new(move |request| google.answer(request))
}
