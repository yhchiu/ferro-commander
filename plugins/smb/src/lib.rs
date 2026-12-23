//! Plugin for Samba and Windows shares.

mod convert;
mod fs;
mod session;

use ferro_plugin::{
    ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, VPath, Vfs, VfsError},
};
use session::{Session, Settings};

struct SmbPlugin;

impl Plugin for SmbPlugin {
    fn manifest() -> Manifest {
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        Manifest {
            id: "smb".into(),
            name: text("Samba / Windows share", "Samba／Windows 共用資料夾"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: vec!["smb".into()],
            fields: vec![
                Field::new(keys::HOST, text("Server", "伺服器"), FieldKind::Text).required(),
                Field::new(
                    keys::PATH,
                    text("Share (empty: list all)", "共用資料夾（留空列出全部）"),
                    FieldKind::Text,
                ),
                Field::new(
                    keys::USER,
                    text("User (empty: guest)", "使用者（留空為訪客）"),
                    FieldKind::Text,
                ),
                Field::new(
                    keys::PASSWORD,
                    text("Password", "密碼"),
                    FieldKind::Password,
                ),
                Field::new("domain", text("Domain", "網域"), FieldKind::Text).advanced(),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number).advanced(),
                Field::new(
                    "encrypt",
                    text("Require encryption (SMB 3)", "必須加密（SMB 3）"),
                    FieldKind::Toggle,
                )
                .default_value("false")
                .advanced(),
            ],
            asks_for_password: false,
            uses_proxy: false,
        }
    }

    fn connect(request: &ConnectRequest, _user: &dyn User) -> Result<Box<dyn Vfs>> {
        // People paste `\\server\share` as they know it from Windows.
        let address = request.get(keys::HOST).replace('\\', "/");
        let mut address = address.trim_matches('/').splitn(2, '/');
        let host = address.next().unwrap_or_default().to_owned();
        if host.is_empty() {
            return Err(VfsError::other("no server was given"));
        }
        let share = VPath::new(address.next().unwrap_or_default());
        let folder = request.get(keys::PATH).replace('\\', "/");
        let home = VPath::new(&format!("{share}/{folder}"));

        let (domain, user) = match request.get(keys::USER).split_once('\\') {
            Some((domain, user)) => (domain, user),
            None => (request.get("domain"), request.get(keys::USER)),
        };
        let settings = Settings {
            port: request.port(445)?,
            host,
            domain: domain.to_owned(),
            user: user.to_owned(),
            password: request.raw(keys::PASSWORD).to_owned(),
            encrypt: request.is_on("encrypt"),
        };
        Ok(Box::new(fs::SmbFs::new(Session::connect(settings)?, home)?))
    }
}

ferro_plugin::export_plugin!(SmbPlugin);
