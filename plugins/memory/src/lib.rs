//! Example plugin: a file system that lives in memory.
//!
//! It is the smallest complete plugin, meant as a starting point for new ones.
//! It is also what the tests of the plugin interface load.

use ferro_plugin::{ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, keys, vfs::*};
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Write},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// File systems by name, with the password that was used first. They last as
/// long as the program runs.
static KNOWN: Mutex<BTreeMap<String, (String, Nodes)>> = Mutex::new(BTreeMap::new());

struct MemoryPlugin;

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
                Field::new(
                    keys::PASSWORD,
                    Text::new("Password").with("zh-TW", "密碼"),
                    FieldKind::Password,
                ),
            ],
        }
    }

    fn connect(request: &ConnectRequest) -> Result<Box<dyn Vfs>> {
        let name = request.get("name");
        if name.is_empty() {
            return Err(VfsError::new(ErrorKind::AuthFailed, "a name is required"));
        }
        let password = request.raw(keys::PASSWORD);
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        let (expected, nodes) = known.entry(name.to_owned()).or_insert_with(|| {
            log::info!("created {name}");
            (password.to_owned(), Nodes::default())
        });
        if password != expected {
            return Err(ErrorKind::AuthFailed.into());
        }
        Ok(Box::new(MemoryFs {
            name: name.to_owned(),
            nodes: nodes.clone(),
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
    },
}

/// Every item but the root, which always exists.
type Nodes = Arc<Mutex<BTreeMap<VPath, Node>>>;

struct MemoryFs {
    name: String,
    nodes: Nodes,
}

fn lock(nodes: &Nodes) -> MutexGuard<'_, BTreeMap<VPath, Node>> {
    nodes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn entry(path: &VPath, node: &Node) -> Entry {
    let name = path.name().unwrap_or("/");
    match node {
        Node::Dir => Entry::new(name, Kind::Dir),
        Node::File { data, modified } => Entry {
            size: data.len() as u64,
            modified: *modified,
            ..Entry::new(name, Kind::File)
        },
    }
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
        Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED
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
            Some(Node::File { modified, .. }) => {
                *modified = change.modified.or(*modified);
                Ok(())
            }
            Some(Node::Dir) => Ok(()),
            None => Err(ErrorKind::NotFound.into()),
        }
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
    data: Vec<u8>,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.data.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(self: Box<Self>) -> Result<()> {
        let node = Node::File {
            data: Arc::new(self.data),
            modified: None,
        };
        lock(&self.nodes).insert(self.path, node);
        Ok(())
    }
}
