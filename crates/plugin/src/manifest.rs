use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Keys that mean the same in every plugin. Using them lets the program fill
/// the form from an address such as `ftp://user@files.example:2121/pub`.
pub mod keys {
    pub const HOST: &str = "host";
    pub const PORT: &str = "port";
    pub const USER: &str = "user";
    pub const PASSWORD: &str = "password";
    /// Folder to open first.
    pub const PATH: &str = "path";
    /// Fingerprint of a certificate the user decided to trust. The host sets it
    /// after [`ferro_vfs::ErrorKind::UntrustedCertificate`]; it is not a field.
    pub const TRUSTED_CERTIFICATE: &str = "trusted_certificate";
    /// The proxy server to connect through, such as
    /// `http://user:password@proxy.example:3128`, or `socks5h://…` for SOCKS version
    /// 5, where the proxy server looks up the names. There is always a port, and
    /// special characters are written as `%xx`. The host sets it if [`super::Manifest::uses_proxy`] is true; it is not a
    /// field.
    pub const PROXY: &str = "proxy";
}

/// Text in one or more languages, keyed by a tag such as `en` or `zh-TW`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Text(BTreeMap<String, String>);

impl Text {
    pub fn new(english: &str) -> Self {
        Self::default().with("en", english)
    }

    pub fn with(mut self, language: &str, text: &str) -> Self {
        self.0.insert(language.into(), text.into());
        self
    }

    /// The text in `language`, or else in English, or else in any language.
    pub fn get(&self, language: &str) -> &str {
        self.0
            .get(language)
            .or_else(|| self.0.get("en"))
            .or_else(|| self.0.values().next())
            .map_or("", String::as_str)
    }
}

/// What a plugin tells about itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    /// Stable identifier, stored with saved connections.
    pub id: String,
    pub name: Text,
    pub version: String,
    /// Address schemes the plugin handles, the preferred one first.
    pub schemes: Vec<String>,
    /// The connection form, in display order.
    pub fields: Vec<Field>,
    /// Whether the plugin asks for a missing password itself, if one is needed at
    /// all. Otherwise the form insists on it before connecting.
    #[serde(default)]
    pub asks_for_password: bool,
    /// Whether the plugin lets the user log in with [`crate::User::browse`] and keeps
    /// that with [`crate::User::keeper`]. The form then asks whether that is wanted.
    #[serde(default)]
    pub keeps_login: bool,
    /// Whether the plugin heeds [`keys::PROXY`].
    #[serde(default)]
    pub uses_proxy: bool,
    /// Files whose contents the plugin can open as a file system. A plugin that has
    /// nothing else has no address schemes, and no form for connections.
    #[serde(default)]
    pub files: Vec<FileType>,
}

/// A type of file whose contents are a file system.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileType {
    /// Stable identifier, unique within the plugin.
    pub id: String,
    pub name: Text,
    /// How names of such files end, in small letters and without the first dot, such
    /// as `tar.gz`. The preferred one comes first.
    pub endings: Vec<String>,
    /// What can be chosen for opening such a file. The plugin must be able to do
    /// without: it asks if something is really necessary.
    #[serde(default)]
    pub fields: Vec<Field>,
    /// Whether the plugin can make new files of this type.
    #[serde(default)]
    pub can_create: bool,
    /// Whether files that are there can be changed, apart from special ones.
    #[serde(default)]
    pub can_change: bool,
    /// What can be chosen for a new one.
    #[serde(default)]
    pub create_fields: Vec<Field>,
}

impl FileType {
    /// Whether a file with this name should be one, and the length of the ending.
    pub fn ending_of(&self, name: &str) -> Option<usize> {
        let ends = |ending: &&String| {
            let start = name.len().checked_sub(ending.len());
            let start = start.filter(|start| *start > 1 && name.is_char_boundary(*start));
            start.is_some_and(|start| {
                name[..start].ends_with('.') && name[start..].eq_ignore_ascii_case(ending)
            })
        };
        let lengths = self.endings.iter().filter(ends).map(String::len);
        lengths.max()
    }
}

/// One input of the connection form.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    /// Key of the value in [`ConnectRequest::values`]. See [`keys`].
    pub key: String,
    pub label: Text,
    pub kind: FieldKind,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub required: bool,
    /// Shown only when the user asks for more options.
    #[serde(default)]
    pub advanced: bool,
}

impl Field {
    pub fn new(key: &str, label: Text, kind: FieldKind) -> Self {
        Self {
            key: key.into(),
            label,
            kind,
            default: String::new(),
            required: false,
            advanced: false,
        }
    }

    pub fn default_value(mut self, value: &str) -> Self {
        self.default = value.into();
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    /// Hidden while typing and never stored in the settings file.
    Password,
    Number,
    /// `true` or `false`.
    Toggle,
    Choice {
        options: Vec<Choice>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: Text,
}

impl Choice {
    pub fn new(value: &str, label: Text) -> Self {
        Self {
            value: value.into(),
            label,
        }
    }
}

/// The filled-in connection form.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnectRequest {
    pub values: BTreeMap<String, String>,
}

impl ConnectRequest {
    /// The value of a field, or an empty string.
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", |value| value.trim())
    }

    /// The value exactly as typed. Passwords may start or end with spaces.
    pub fn raw(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    pub fn is_on(&self, key: &str) -> bool {
        self.get(key) == "true"
    }

    pub fn port(&self, default: u16) -> ferro_vfs::Result<u16> {
        match self.get(keys::PORT) {
            "" => Ok(default),
            text => text.parse().map_err(|_| {
                ferro_vfs::VfsError::other(format!("{text:?} is not a valid port number"))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_types_are_recognised_by_the_end_of_the_name() {
        let kind = FileType {
            endings: vec!["gz".into(), "tar.gz".into()],
            ..FileType::default()
        };
        for (name, expected) in [
            ("a.tar.gz", Some(6)),
            ("A.TAR.GZ", Some(6)),
            ("中文.gz", Some(2)),
            ("a.gz", Some(2)),
            // Without a dot, or with nothing before it, this is no ending.
            ("agz", None),
            ("gz", None),
            (".gz", None),
            ("中", None),
            ("a.gz.txt", None),
        ] {
            assert_eq!(kind.ending_of(name), expected, "{name}");
        }
    }
}
