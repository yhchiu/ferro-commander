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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Whether the plugin heeds [`keys::PROXY`].
    #[serde(default)]
    pub uses_proxy: bool,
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
