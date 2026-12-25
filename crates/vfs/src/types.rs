use serde::{Deserialize, Serialize};
use std::ops::{BitOr, BitOrAssign};

/// What an [`Entry`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Dir,
    /// A symbolic link to anything but a folder, or a broken one.
    LinkToFile,
    /// A symbolic link or junction to a folder.
    LinkToDir,
    /// A device, socket or pipe.
    #[serde(other)]
    Other,
}

impl Kind {
    /// Whether the user can enter it like a folder.
    pub fn is_dir_like(self) -> bool {
        matches!(self, Kind::Dir | Kind::LinkToDir)
    }

    pub fn is_link(self) -> bool {
        matches!(self, Kind::LinkToFile | Kind::LinkToDir)
    }
}

/// One item of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Name in the encoding described in [`crate::names`].
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub size: u64,
    /// Milliseconds since the Unix epoch.
    #[serde(default)]
    pub modified: Option<i64>,
    /// Unix permission bits.
    #[serde(default)]
    pub mode: Option<u32>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub readonly: bool,
    /// Where a symbolic link points, as stored in the link.
    #[serde(default)]
    pub link_target: Option<String>,
    /// Whether the file is on this computer in name only. Its contents are somewhere else,
    /// such as in the cloud, and reading them fetches them first.
    #[serde(default)]
    pub online_only: bool,
}

impl Entry {
    pub fn new(name: impl Into<String>, kind: Kind) -> Self {
        let name = name.into();
        Self {
            hidden: name.starts_with('.'),
            name,
            kind,
            size: 0,
            modified: None,
            mode: None,
            readonly: false,
            link_target: None,
            online_only: false,
        }
    }

    /// Name without its extension, and the extension without its dot. Folders
    /// and names such as `.profile` have no extension.
    pub fn split_name(&self) -> (&str, &str) {
        if self.kind.is_dir_like() {
            (&self.name, "")
        } else {
            split_extension(&self.name)
        }
    }
}

/// Splits `archive.tar.gz` into `archive.tar` and `gz`.
pub(crate) fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => (&name[..dot], &name[dot + 1..]),
        _ => (name, ""),
    }
}

/// What somebody is going to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Which files there are.
    Names,
    /// What is in the files as well.
    Contents,
}

/// Capabilities of a file system, as a set of flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Caps(pub u32);

impl Caps {
    /// Files and folders can be created and changed.
    pub const WRITE: Caps = Caps(1);
    /// [`crate::Vfs::rename`] works.
    pub const RENAME: Caps = Caps(1 << 1);
    /// Modification times can be set.
    pub const SET_MODIFIED: Caps = Caps(1 << 2);
    /// Unix permissions can be set.
    pub const SET_MODE: Caps = Caps(1 << 3);
    pub const SYMLINK: Caps = Caps(1 << 4);
    /// [`crate::Vfs::space`] works.
    pub const SPACE: Caps = Caps(1 << 5);
    /// Files live on this computer: they can be opened by other programs and
    /// moved to the trash.
    pub const LOCAL: Caps = Caps(1 << 6);
    /// Files can only be written as a whole: [`crate::WriteMode::Append`] fails with
    /// [`crate::ErrorKind::Unsupported`].
    pub const WHOLE_FILES: Caps = Caps(1 << 7);
    /// A file appears once it is written completely, and what was there before stays
    /// until then. There is no use in writing it under another name first.
    pub const APPEARS_COMPLETE: Caps = Caps(1 << 8);
    /// Items can be marked as read-only and as hidden, like on Windows.
    pub const SET_MARKS: Caps = Caps(1 << 9);
    /// A file gets the time in [`WriteOptions::meta`], even if that of a file which is
    /// already there cannot be changed.
    pub const KEEPS_MODIFIED: Caps = Caps(1 << 10);

    pub const fn has(self, other: Caps) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Caps {
    type Output = Caps;
    fn bitor(self, rhs: Caps) -> Caps {
        Caps(self.0 | rhs.0)
    }
}

impl BitOrAssign for Caps {
    fn bitor_assign(&mut self, rhs: Caps) {
        self.0 |= rhs.0;
    }
}

/// Capacity of a volume in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub total: u64,
    /// Available to the current user.
    pub free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    /// Fail if the file exists.
    CreateNew,
    /// Create the file or replace its contents.
    Overwrite,
    /// Continue at the end of an existing file.
    Append,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteOptions {
    pub mode: WriteMode,
    /// Number of bytes that will be written, if known.
    #[serde(default)]
    pub size: Option<u64>,
    /// Attributes that the file will get by [`crate::Vfs::set_meta`]. Some file
    /// systems have to know them before the data. Those with
    /// [`Caps::KEEPS_MODIFIED`] get the time only this way.
    #[serde(default)]
    pub meta: MetaChange,
}

impl WriteOptions {
    pub fn new(mode: WriteMode) -> Self {
        Self {
            mode,
            size: None,
            meta: MetaChange::default(),
        }
    }
}

/// Attributes to apply; `None` leaves one alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MetaChange {
    /// Milliseconds since the Unix epoch.
    #[serde(default)]
    pub modified: Option<i64>,
    #[serde(default)]
    pub mode: Option<u32>,
    /// The mark of Windows, which has nothing to do with the permissions.
    #[serde(default)]
    pub readonly: Option<bool>,
    #[serde(default)]
    pub hidden: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_split_at_the_last_dot() {
        let split = |name: &str, kind| {
            let entry = Entry::new(name, kind);
            let (stem, ext) = entry.split_name();
            (stem.to_owned(), ext.to_owned())
        };
        assert_eq!(split("a.tar.gz", Kind::File), ("a.tar".into(), "gz".into()));
        assert_eq!(
            split(".profile", Kind::File),
            (".profile".into(), "".into())
        );
        assert_eq!(
            split("trailing.", Kind::File),
            ("trailing.".into(), "".into())
        );
        assert_eq!(split("v1.2", Kind::Dir), ("v1.2".into(), "".into()));
    }

    #[test]
    fn caps_combine() {
        let caps = Caps::WRITE | Caps::SPACE;
        assert!(caps.has(Caps::SPACE));
        assert!(!caps.has(Caps::SPACE | Caps::RENAME));
    }
}
