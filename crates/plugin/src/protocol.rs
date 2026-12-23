use ferro_vfs::{Caps, MetaChange, VPath, WriteOptions};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Requests of [`crate::abi::PluginTable::call`]. In JSON, `op` names the
/// variant: `{"op": "list", "path": "/music"}`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Returns an [`Info`].
    Info,
    /// Returns an array of [`ferro_vfs::Entry`].
    List {
        path: VPath,
    },
    /// Returns an [`ferro_vfs::Entry`].
    Stat {
        path: VPath,
    },
    /// This and all following requests but `Space` return `null`.
    CreateDir {
        path: VPath,
    },
    RemoveFile {
        path: VPath,
    },
    RemoveDir {
        path: VPath,
    },
    Rename {
        from: VPath,
        to: VPath,
        overwrite: bool,
    },
    SetMeta {
        path: VPath,
        change: MetaChange,
    },
    CreateSymlink {
        path: VPath,
        target: String,
    },
    Sync {
        path: VPath,
    },
    /// Returns a [`ferro_vfs::Space`].
    Space {
        path: VPath,
    },
}

/// Requests of [`crate::abi::PluginTable::open`].
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum OpenRequest {
    Read { path: VPath, offset: u64 },
    Write { path: VPath, options: WriteOptions },
}

/// What to do with a file whose contents are a file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileMode {
    /// Use the contents that are there.
    #[default]
    Open,
    /// Begin a new file, where there is none yet.
    Create,
    /// Begin a new file, which takes the place of the one that is there.
    Replace,
}

/// A file, such as an archive, whose contents are a file system.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileRequest {
    /// Where the file is in the file system that comes with the request.
    pub path: VPath,
    /// The [`crate::FileType::id`]. Empty if the plugin has to find out from the
    /// contents, which it always does if they are something else.
    #[serde(default)]
    pub file_type: String,
    #[serde(default)]
    pub mode: FileMode,
    /// The fields of the file type, and answers to earlier questions.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// The language of the user, such as `zh-TW`. A hint for how names are encoded.
    #[serde(default)]
    pub language: String,
}

impl FileRequest {
    pub fn new(path: VPath) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    /// The value exactly as typed, or an empty string.
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }
}

/// What the other side needs to know about a new session.
#[derive(Debug, Serialize, Deserialize)]
pub struct Info {
    pub label: String,
    pub home: VPath,
    pub caps: Caps,
}
