//! FTP and FTPS plugin.

mod connection;
mod encoding;
mod fs;
mod listing;
mod pool;
mod replace;
mod tls;

use connection::{Security, Settings};
use encoding::NameEncoding;
use ferro_net::proxy;
use ferro_plugin::{
    Choice, ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, Vfs, VfsError},
};

struct FtpPlugin;

/// How to encrypt. An address that somebody typed can ask for more than the setting.
fn security(scheme: &str, request: &ConnectRequest) -> Result<Security> {
    let security = match request.get("security") {
        "" | "auto" => Security::Opportunistic,
        "explicit" => Security::Explicit,
        "implicit" => Security::Implicit,
        "none" => Security::None,
        other => {
            return Err(VfsError::other(format!(
                "unknown encryption setting {other:?}"
            )));
        }
    };
    Ok(match (security, scheme) {
        (Security::Opportunistic, "ftpes") => Security::Explicit,
        // On the usual port of FTP, the encryption can only start later.
        (Security::Opportunistic, "ftps") if request.port(990)? == 21 => Security::Explicit,
        (Security::Opportunistic, "ftps") => Security::Implicit,
        _ => security,
    })
}

impl Plugin for FtpPlugin {
    fn manifest() -> Manifest {
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        Manifest {
            id: "ftp".into(),
            name: text("FTP", "FTP"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: vec!["ftp".into(), "ftps".into(), "ftpes".into()],
            fields: vec![
                Field::new(keys::HOST, text("Server", "伺服器"), FieldKind::Text).required(),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number),
                Field::new(
                    keys::USER,
                    text("User (empty: anonymous)", "使用者（留空為匿名）"),
                    FieldKind::Text,
                ),
                Field::new(
                    keys::PASSWORD,
                    text("Password", "密碼"),
                    FieldKind::Password,
                ),
                Field::new(
                    "security",
                    text("Encryption", "加密"),
                    FieldKind::Choice {
                        options: vec![
                            Choice::new(
                                "auto",
                                text("TLS if the server offers it", "伺服器支援時使用 TLS"),
                            ),
                            Choice::new("explicit", text("Require TLS", "必須使用 TLS")),
                            Choice::new(
                                "implicit",
                                text("Implicit TLS (port 990)", "隱式 TLS（連接埠 990）"),
                            ),
                            Choice::new("none", text("None (insecure)", "不加密（不安全）")),
                        ],
                    },
                )
                .default_value("auto"),
                Field::new(keys::PATH, text("Folder", "起始資料夾"), FieldKind::Text).advanced(),
                Field::new(
                    "encoding",
                    text("File name encoding", "檔名編碼"),
                    FieldKind::Choice {
                        options: NameEncoding::ALL
                            .iter()
                            .map(|encoding| Choice::new(encoding.id(), encoding.title()))
                            .collect(),
                    },
                )
                .default_value("utf-8")
                .advanced(),
                Field::new("active", text("Active mode", "主動模式"), FieldKind::Toggle)
                    .default_value("false")
                    .advanced(),
            ],
            asks_for_password: false,
            uses_proxy: true,
        }
    }

    fn connect(request: &ConnectRequest, _user: &dyn User) -> Result<Box<dyn Vfs>> {
        let host = request.get(keys::HOST);
        let (scheme, host) = host.split_once("://").unwrap_or(("ftp", host));
        let host = host.trim_matches(['[', ']']).to_owned();
        if host.is_empty() {
            return Err(VfsError::other("no server was given"));
        }
        let security = security(scheme, request)?;
        let (user, password) = match request.get(keys::USER) {
            "" => ("anonymous".to_owned(), "anonymous@".to_owned()),
            user => (user.to_owned(), request.raw(keys::PASSWORD).to_owned()),
        };
        let settings = Settings {
            port: request.port(if security == Security::Implicit {
                990
            } else {
                21
            })?,
            host,
            user,
            password,
            security,
            encoding: NameEncoding::from_id(request.get("encoding"))?,
            active: request.is_on("active"),
            trusted_certificate: request.get(keys::TRUSTED_CERTIFICATE).to_owned(),
            proxy: proxy::parse(request.get(keys::PROXY))?,
        };
        Ok(Box::new(fs::FtpFs::connect(
            settings,
            request.get(keys::PATH),
        )?))
    }
}

ferro_plugin::export_plugin!(FtpPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_can_ask_for_encryption() {
        let security = |scheme, port: &str, setting: &str| {
            let mut request = ConnectRequest::default();
            for (key, value) in [(keys::PORT, port), ("security", setting)] {
                request.values.insert(key.into(), value.into());
            }
            security(scheme, &request).unwrap()
        };
        assert_eq!(security("ftp", "", "auto"), Security::Opportunistic);
        assert_eq!(security("ftps", "", "auto"), Security::Implicit);
        assert_eq!(security("ftps", "21", "auto"), Security::Explicit);
        assert_eq!(security("ftpes", "2121", "auto"), Security::Explicit);
        // What was chosen in the form wins.
        assert_eq!(security("ftps", "", "none"), Security::None);
    }
}
