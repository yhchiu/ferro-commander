//! Plugin for servers with SSH.

mod convert;
mod fs;
mod host_key;
mod login;
mod session;
#[cfg(test)]
mod tests;

use ferro_net::proxy::{self, Proxy};
use ferro_plugin::{
    ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, Vfs, VfsError},
};
use host_key::{Known, TRUSTED_KEY};
use login::{PASSPHRASE, Secrets};
use session::Session;
use std::{env, ffi::OsString, path::PathBuf};

const KEY_FILE: &str = "key_file";

/// Where to connect to, and what this computer has for it.
#[derive(Debug, Clone, Default)]
struct Settings {
    host: String,
    port: u16,
    user: String,
    key_file: Option<PathBuf>,
    /// Where OpenSSH keeps keys and known servers.
    ssh_folder: Option<PathBuf>,
    /// Where the agent can be reached that keeps unlocked keys.
    agent: Option<OsString>,
    proxy: Option<Proxy>,
}

impl Settings {
    fn new(host: &str, port: u16) -> Self {
        Self {
            host: host.to_owned(),
            port,
            ..Self::default()
        }
    }

    fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

struct SftpPlugin;

impl Plugin for SftpPlugin {
    fn manifest() -> Manifest {
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        Manifest {
            id: "sftp".into(),
            name: text("SFTP", "SFTP"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: vec!["sftp".into()],
            fields: vec![
                Field::new(keys::HOST, text("Server", "伺服器"), FieldKind::Text).required(),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number)
                    .default_value("22"),
                Field::new(
                    keys::USER,
                    text(
                        "User (empty: as on this computer)",
                        "使用者（留空為這台電腦的使用者）",
                    ),
                    FieldKind::Text,
                ),
                Field::new(
                    keys::PASSWORD,
                    text(
                        "Password (empty: ask if it is needed)",
                        "密碼（留空則需要時再詢問）",
                    ),
                    FieldKind::Password,
                ),
                Field::new(
                    KEY_FILE,
                    text(
                        "Key file (empty: SSH agent and usual files)",
                        "金鑰檔（留空使用 SSH agent 與常用的檔案）",
                    ),
                    FieldKind::Text,
                ),
                Field::new(
                    PASSPHRASE,
                    text("Passphrase of the key file", "金鑰檔的通行碼"),
                    FieldKind::Password,
                )
                .advanced(),
                Field::new(
                    keys::PATH,
                    text("Folder (empty: your own)", "資料夾（留空為自己的資料夾）"),
                    FieldKind::Text,
                )
                .advanced(),
            ],
            asks_for_password: true,
            uses_proxy: true,
            ..Manifest::default()
        }
    }

    fn connect(request: &ConnectRequest, user: &dyn User) -> Result<Box<dyn Vfs>> {
        let host = request.get(keys::HOST);
        if host.is_empty() {
            return Err(VfsError::other("no server was given"));
        }
        let name = match request.get(keys::USER) {
            "" => ["USER", "LOGNAME", "USERNAME"]
                .iter()
                .find_map(|name| env::var(name).ok())
                .unwrap_or_default(),
            name => name.to_owned(),
        };
        let home = env::home_dir();
        let key_file = match request.get(KEY_FILE) {
            "" => None,
            file => Some(match (file.strip_prefix("~/"), &home) {
                (Some(file), Some(home)) => home.join(file),
                _ => PathBuf::from(file),
            }),
        };
        let settings = Settings {
            user: name,
            key_file,
            ssh_folder: home.map(|home| home.join(".ssh")),
            agent: env::var_os("SSH_AUTH_SOCK"),
            proxy: proxy::parse(request.get(keys::PROXY))?,
            ..Settings::new(host, request.port(22)?)
        };
        let secret = |key: &str| Some(request.raw(key).to_owned()).filter(|text| !text.is_empty());
        let secrets = Secrets::new(secret(keys::PASSWORD), secret(PASSPHRASE));
        let known = Known::new(&settings, request.get(TRUSTED_KEY));
        let session = Session::connect(settings, known, secrets, user)?;
        Ok(Box::new(fs::SftpFs::new(session, request.get(keys::PATH))?))
    }
}

ferro_plugin::export_plugin!(SftpPlugin);
