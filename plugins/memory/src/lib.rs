//! Example plugin: a file system that lives in memory.
//!
//! It is the smallest complete plugin, meant as a starting point for new ones.
//! It is also what the tests of the plugin interface load.
//!
//! A file system can also be kept in a file, which is then opened like an archive.

use ferro_net::browser::{Browser, WayBack, random_letters};
use ferro_plugin::{
    ConnectRequest, Field, FieldKind, FileMode, FileRequest, FileType, Manifest, Page, Plugin,
    Question, Text, User, keys, vfs::*,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Read, Write},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// File systems by name, with the password that was used first. They last as
/// long as the program runs.
static KNOWN: Mutex<BTreeMap<String, (String, Nodes)>> = Mutex::new(BTreeMap::new());

/// What lets somebody in without the browser, by the name of the file system. Each one
/// can be used once.
static TICKETS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

struct MemoryPlugin;

fn password_field() -> Field {
    let label = Text::new("Password").with("zh-TW", "密碼");
    Field::new(keys::PASSWORD, label, FieldKind::Password)
}

/// Asks for the password of something that has one.
fn ask_for_password(user: &dyn User) -> Result<String> {
    let answer = user.ask(&Question {
        title: Text::new("Password needed").with("zh-TW", "需要密碼"),
        fields: vec![password_field()],
        ..Default::default()
    })?;
    Ok(answer.get(keys::PASSWORD).to_owned())
}

/// Lets the user log in with the browser, unless there is a ticket from the last time.
fn log_in(name: &str, request: &ConnectRequest, user: &dyn User) -> Result<()> {
    let tickets = || TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
    let ticket = tickets().remove(name);
    if ticket.is_none_or(|ticket| request.get("ticket") != ticket) {
        let mut browser = Browser::new(WayBack {
            host: "127.0.0.1",
            port: 0,
            path: "/",
        })?;
        // There is no service, so the browser comes back at once.
        let address = format!("{}?state={}", browser.address(), browser.state());
        let page = Page {
            title: Text::new(&format!("Log in to {name}")).with("zh-TW", &format!("登入 {name}")),
            address,
            ..Page::default()
        };
        user.browse(&page, &mut || browser.poll().is_some())?;
    }
    let ticket = random_letters()?;
    tickets().insert(name.to_owned(), ticket.clone());
    if let Some(keeper) = user.keeper() {
        // Without it the user has to log in again the next time.
        let _ = keeper.keep(&[("ticket".to_owned(), ticket)].into());
    }
    Ok(())
}

impl Plugin for MemoryPlugin {
    fn manifest() -> Manifest {
        Manifest {
            id: "memory".into(),
            name: Text::new("Memory").with("zh-TW", "記憶體"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: vec!["mem".into()],
            fields: vec![
                Field::new(
                    "name",
                    Text::new("Name").with("zh-TW", "名稱"),
                    FieldKind::Text,
                )
                .required(),
                password_field(),
                Field::new(
                    "size",
                    Text::new("Size in bytes, or empty").with("zh-TW", "容量（位元組），可留空"),
                    FieldKind::Number,
                ),
                Field::new(
                    "careful",
                    Text::new("Ask before creating it").with("zh-TW", "建立前先詢問"),
                    FieldKind::Toggle,
                )
                .advanced(),
                Field::new(
                    "browser",
                    Text::new("Log in with the browser").with("zh-TW", "用瀏覽器登入"),
                    FieldKind::Toggle,
                )
                .advanced(),
            ],
            asks_for_password: true,
            keeps_login: true,
            files: vec![FileType {
                id: "memory".into(),
                name: Text::new("Memory").with("zh-TW", "記憶體"),
                endings: vec!["mem".into()],
                fields: Vec::new(),
                can_create: true,
                can_change: true,
                create_fields: vec![password_field()],
            }],
            ..Manifest::default()
        }
    }

    fn connect(request: &ConnectRequest, user: &dyn User) -> Result<Box<dyn Vfs>> {
        let name = request.get("name");
        if name.is_empty() {
            return Err(VfsError::new(ErrorKind::AuthFailed, "a name is required"));
        }
        let size = match request.get("size") {
            "" => None,
            text => {
                let size = text.parse::<u64>();
                Some(size.map_err(|error| VfsError::other(format!("size: {error}")))?)
            }
        };
        if request.is_on("browser") {
            log_in(name, request, user)?;
        }
        let mut password = request.raw(keys::PASSWORD).to_owned();
        let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        let expected = known().get(name).map(|(password, _)| password.clone());
        match expected {
            None if request.is_on("careful") && request.get("confirmed") != name => {
                user.ask(&Question {
                    title: Text::new("Unknown name").with("zh-TW", "未知的名稱"),
                    text: Text::new("There is nothing with this name yet:")
                        .with("zh-TW", "還沒有這個名稱的內容："),
                    detail: name.to_owned(),
                    is_risky: true,
                    // Do not ask again next time.
                    remember: [("confirmed".to_owned(), name.to_owned())].into(),
                    accept: Text::new("Create it").with("zh-TW", "建立"),
                    ..Default::default()
                })?;
            }
            Some(expected) if password.is_empty() && !expected.is_empty() => {
                password = ask_for_password(user)?;
            }
            _ => {}
        }
        let mut known = known();
        let (expected, nodes) = known.entry(name.to_owned()).or_insert_with(|| {
            log::info!("created {name}");
            (password.clone(), Nodes::default())
        });
        if password != *expected {
            return Err(ErrorKind::AuthFailed.into());
        }
        Ok(Box::new(MemoryFs {
            name: name.to_owned(),
            nodes: nodes.clone(),
            size,
            file: None,
        }))
    }

    fn open_file(
        request: &FileRequest,
        around: Arc<dyn Vfs>,
        user: &dyn User,
    ) -> Result<Box<dyn Vfs>> {
        let mut password = request.get(keys::PASSWORD).to_owned();
        let mut nodes = BTreeMap::new();
        if request.mode == FileMode::Open {
            let content = read_file(&*around, &request.path)?;
            if password.is_empty() && !content.password.is_empty() {
                password = ask_for_password(user)?;
            }
            // An example of a question, not of how to protect anything.
            if password != content.password {
                return Err(ErrorKind::AuthFailed.into());
            }
            nodes.extend(content.items.into_iter().map(|(path, data)| {
                let node = match data {
                    Some(data) => Node::file(data.into()),
                    None => Node::Dir,
                };
                (path, node)
            }));
        }
        Ok(Box::new(MemoryFs {
            name: request.path.name().unwrap_or_default().to_owned(),
            nodes: Arc::new(Mutex::new(nodes)),
            size: None,
            file: Some(File {
                around,
                path: request.path.clone(),
                password,
                mode: Mutex::new(request.mode),
            }),
        }))
    }
}

ferro_plugin::export_plugin!(MemoryPlugin);

#[derive(Clone)]
enum Node {
    Dir,
    File {
        data: Arc<Vec<u8>>,
        modified: Option<i64>,
        readonly: bool,
        hidden: bool,
    },
}

impl Node {
    fn file(data: Arc<Vec<u8>>) -> Self {
        Self::File {
            data,
            modified: None,
            readonly: false,
            hidden: false,
        }
    }
}

/// Every item but the root, which always exists.
type Nodes = Arc<Mutex<BTreeMap<VPath, Node>>>;

struct MemoryFs {
    name: String,
    nodes: Nodes,
    /// Bytes that all files can have together, if there is a limit.
    size: Option<u64>,
    /// Where to keep everything.
    file: Option<File>,
}

struct File {
    around: Arc<dyn Vfs>,
    path: VPath,
    password: String,
    mode: Mutex<FileMode>,
}

/// What such a file consists of.
#[derive(Default, Serialize, Deserialize)]
struct Content {
    password: String,
    /// The data of files. Folders have none.
    items: BTreeMap<VPath, Option<Vec<u8>>>,
}

/// The beginning of every such file.
const SIGNATURE: &[u8] = b"ferro memory\n";

fn read_file(fs: &dyn Vfs, path: &VPath) -> Result<Content> {
    let mut data = Vec::new();
    let mut file = fs.open_read(path, 0)?;
    file.by_ref()
        .take(SIGNATURE.len() as u64)
        .read_to_end(&mut data)?;
    if data != SIGNATURE {
        return Err(ErrorKind::Unsupported.into());
    }
    data.clear();
    file.read_to_end(&mut data)?;
    serde_json::from_slice(&data)
        .map_err(|error| VfsError::new(ErrorKind::Damaged, error.to_string()))
}

impl File {
    fn write(&self, nodes: &Nodes) -> Result<()> {
        let items = lock(nodes).clone().into_iter().map(|(path, node)| {
            let data = match node {
                Node::Dir => None,
                Node::File { data, .. } => Some(data.to_vec()),
            };
            (path, data)
        });
        let content = Content {
            password: self.password.clone(),
            items: items.collect(),
        };
        let content = serde_json::to_vec(&content);
        let content = content.map_err(|error| VfsError::other(error.to_string()))?;
        let size = (SIGNATURE.len() + content.len()) as u64;
        let mut file = NewFile::create(self.around.clone(), self.path.clone(), Some(size))?;
        file.write_all(SIGNATURE)?;
        file.write_all(&content)?;
        let mut mode = self.mode.lock().unwrap_or_else(PoisonError::into_inner);
        file.finish(*mode != FileMode::Create)?;
        *mode = FileMode::Open;
        Ok(())
    }
}

fn lock(nodes: &Nodes) -> MutexGuard<'_, BTreeMap<VPath, Node>> {
    nodes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn entry(path: &VPath, node: &Node) -> Entry {
    let name = path.name().unwrap_or("/");
    match node {
        Node::Dir => Entry::new(name, Kind::Dir),
        Node::File {
            data,
            modified,
            readonly,
            hidden,
        } => Entry {
            size: data.len() as u64,
            modified: *modified,
            readonly: *readonly,
            hidden: *hidden,
            owner: Some("memory".into()),
            attributes: Some(u32::from(*readonly) | u32::from(*hidden) << 1),
            ..Entry::new(name, Kind::File)
        },
    }
}

/// Bytes that all files have together, except for one.
fn used(nodes: &Nodes, except: Option<&VPath>) -> u64 {
    let nodes = lock(nodes);
    let sizes = nodes.iter().map(|(path, node)| match node {
        Node::File { data, .. } if Some(path) != except => data.len() as u64,
        _ => 0,
    });
    sizes.sum()
}

/// Checks that `path` can be created.
fn check_parent(nodes: &BTreeMap<VPath, Node>, path: &VPath) -> Result<()> {
    match path.parent() {
        None => Err(ErrorKind::AlreadyExists.into()),
        Some(parent) if parent.is_root() => Ok(()),
        Some(parent) => match nodes.get(&parent) {
            Some(Node::Dir) => Ok(()),
            Some(Node::File { .. }) => Err(ErrorKind::NotADirectory.into()),
            None => Err(ErrorKind::NotFound.into()),
        },
    }
}

impl Vfs for MemoryFs {
    fn label(&self) -> String {
        format!("mem://{}", self.name)
    }

    fn caps(&self) -> Caps {
        let mut caps = Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED;
        if self.file.is_some() {
            // Changes in a file take effect together. As a server, this wants to be treated
            // like most others.
            caps |= Caps::APPEARS_COMPLETE;
        } else {
            caps |= Caps::SET_MARKS;
        }
        match self.size {
            Some(_) => caps | Caps::SPACE,
            None => caps,
        }
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let nodes = lock(&self.nodes);
        if !dir.is_root() {
            match nodes.get(dir) {
                Some(Node::Dir) => {}
                Some(Node::File { .. }) => return Err(ErrorKind::NotADirectory.into()),
                None => {
                    return Err(VfsError::new(
                        ErrorKind::NotFound,
                        format!("no folder {dir}"),
                    ));
                }
            }
        }
        Ok(nodes
            .iter()
            .filter(|(path, _)| path.parent().as_ref() == Some(dir))
            .map(|(path, node)| entry(path, node))
            .collect())
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        if path.is_root() {
            return Ok(entry(path, &Node::Dir));
        }
        let nodes = lock(&self.nodes);
        nodes
            .get(path)
            .map(|node| entry(path, node))
            .ok_or_else(|| ErrorKind::NotFound.into())
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        // Lets the tests check that a panic stays inside the plugin.
        assert!(path.name() != Some("panic"), "asked to panic");
        match lock(&self.nodes).get(path) {
            Some(Node::File { data, .. }) => {
                let mut cursor = Cursor::new(SharedBytes(data.clone()));
                cursor.set_position(offset);
                Ok(Box::new(cursor))
            }
            Some(Node::Dir) => Err(ErrorKind::IsADirectory.into()),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let nodes = lock(&self.nodes);
        check_parent(&nodes, path)?;
        let data = match (nodes.get(path), options.mode) {
            (Some(Node::Dir), _) => return Err(ErrorKind::IsADirectory.into()),
            (Some(_), WriteMode::CreateNew) => return Err(ErrorKind::AlreadyExists.into()),
            (Some(Node::File { data, .. }), WriteMode::Append) => data.to_vec(),
            (None, WriteMode::Append) => return Err(ErrorKind::NotFound.into()),
            _ => Vec::new(),
        };
        Ok(Box::new(Writer {
            nodes: self.nodes.clone(),
            path: path.clone(),
            size: self.size,
            data,
        }))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        let mut nodes = lock(&self.nodes);
        check_parent(&nodes, path)?;
        if nodes.contains_key(path) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        nodes.insert(path.clone(), Node::Dir);
        Ok(())
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let mut nodes = lock(&self.nodes);
        match nodes.get(path) {
            Some(Node::File { .. }) => {
                nodes.remove(path);
                Ok(())
            }
            Some(Node::Dir) => Err(ErrorKind::IsADirectory.into()),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        let mut nodes = lock(&self.nodes);
        match nodes.get(path) {
            Some(Node::Dir) if nodes.keys().any(|k| k != path && k.starts_with(path)) => {
                Err(ErrorKind::NotEmpty.into())
            }
            Some(Node::Dir) => {
                nodes.remove(path);
                Ok(())
            }
            Some(Node::File { .. }) => Err(ErrorKind::NotADirectory.into()),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let mut nodes = lock(&self.nodes);
        check_parent(&nodes, to)?;
        if !nodes.contains_key(from) {
            return Err(ErrorKind::NotFound.into());
        }
        if to != from && to.starts_with(from) {
            return Err(VfsError::other("cannot move a folder into itself"));
        }
        if nodes.contains_key(to) && !overwrite {
            return Err(ErrorKind::AlreadyExists.into());
        }
        let moved: Vec<VPath> = nodes
            .keys()
            .filter(|k| k.starts_with(from))
            .cloned()
            .collect();
        for path in moved {
            let rest = path.relative_to(from).unwrap_or_default().to_owned();
            if let Some(node) = nodes.remove(&path) {
                nodes.insert(to.resolve(&format!("./{rest}")), node);
            }
        }
        Ok(())
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        match lock(&self.nodes).get_mut(path) {
            Some(Node::File {
                modified,
                readonly,
                hidden,
                ..
            }) => {
                *modified = change.modified.or(*modified);
                *readonly = change.readonly.unwrap_or(*readonly);
                *hidden = change.hidden.unwrap_or(*hidden);
                Ok(())
            }
            Some(Node::Dir) => Ok(()),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn space(&self, _: &VPath) -> Result<Space> {
        let total = self.size.ok_or(ErrorKind::Unsupported)?;
        Ok(Space {
            total,
            free: total.saturating_sub(used(&self.nodes, None)),
        })
    }

    fn sync(&self, _: &VPath) -> Result<()> {
        self.file
            .as_ref()
            .map_or(Ok(()), |file| file.write(&self.nodes))
    }
}

struct SharedBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Collects the data and stores it when finished, so an abandoned write leaves
/// no trace.
struct Writer {
    nodes: Nodes,
    path: VPath,
    size: Option<u64>,
    data: Vec<u8>,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let needed = used(&self.nodes, Some(&self.path)) + (self.data.len() + data.len()) as u64;
        if self.size.is_some_and(|size| size < needed) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.data.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(self: Box<Self>) -> Result<()> {
        let node = Node::file(Arc::new(self.data));
        lock(&self.nodes).insert(self.path, node);
        Ok(())
    }
}
