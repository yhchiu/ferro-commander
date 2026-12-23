//! Plugin for NFS exports, which speaks the protocol itself. Nothing has to be
//! mounted by the system. See ADR 0005.

mod convert;
mod exports;
mod files;
mod fs;
mod session;

use ferro_plugin::{
    Choice, ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, VPath, Vfs, VfsError},
};
use session::{Session, Settings, Version};

/// The user and group the requests are made as. The server believes them.
fn own_numbers() -> (u32, u32) {
    // SAFETY: these cannot fail and have no conditions.
    #[cfg(unix)]
    let numbers = unsafe { (libc::getuid(), libc::getgid()) };
    // Nobody, since Windows has no such numbers.
    #[cfg(not(unix))]
    let numbers = (65_534, 65_534);
    numbers
}

struct NfsPlugin;

impl Plugin for NfsPlugin {
    fn manifest() -> Manifest {
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        let (user, group) = own_numbers();
        let versions = [
            ("auto", text("Automatic", "自動")),
            ("4.1", text("NFS 4.1", "NFS 4.1")),
            ("4.0", text("NFS 4.0", "NFS 4.0")),
            ("3", text("NFS 3", "NFS 3")),
        ];
        Manifest {
            id: "nfs".into(),
            name: text("NFS", "NFS"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: vec!["nfs".into()],
            fields: vec![
                Field::new(keys::HOST, text("Server", "伺服器"), FieldKind::Text).required(),
                Field::new(
                    keys::PATH,
                    text("Folder (empty: list all)", "資料夾（留空列出全部）"),
                    FieldKind::Text,
                ),
                Field::new(
                    "uid",
                    text("User number (UID)", "使用者編號（UID）"),
                    FieldKind::Number,
                )
                .default_value(&user.to_string())
                .advanced(),
                Field::new(
                    "gid",
                    text("Group number (GID)", "群組編號（GID）"),
                    FieldKind::Number,
                )
                .default_value(&group.to_string())
                .advanced(),
                Field::new(
                    "version",
                    text("Version", "版本"),
                    FieldKind::Choice {
                        options: versions
                            .into_iter()
                            .map(|(value, label)| Choice::new(value, label))
                            .collect(),
                    },
                )
                .default_value("auto")
                .advanced(),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number).advanced(),
                Field::new(
                    "mount_port",
                    text(
                        "Port of the mount service (NFS 3)",
                        "掛載服務的連接埠（NFS 3）",
                    ),
                    FieldKind::Number,
                )
                .advanced(),
            ],
            asks_for_password: false,
            uses_proxy: false,
        }
    }

    fn connect(request: &ConnectRequest, _user: &dyn User) -> Result<Box<dyn Vfs>> {
        // People also paste `server:/export` as they know it from `mount`.
        let address = request.get(keys::HOST);
        let (host, folder) = match address.split_once(":/") {
            Some((host, folder)) => (host, VPath::new(folder)),
            None => (address.trim_end_matches('/'), VPath::root()),
        };
        if host.is_empty() {
            return Err(VfsError::other("no server was given"));
        }
        let number = |key: &str, default: u32| match request.get(key) {
            "" => Ok(default),
            text => text
                .parse()
                .map_err(|_| VfsError::other(format!("{text:?} is not a valid number"))),
        };
        let (user, group) = own_numbers();
        let port = |key: &str| match request.get(key) {
            "" => Ok(None),
            text => text
                .parse()
                .map(Some)
                .map_err(|_| VfsError::other(format!("{text:?} is not a valid port"))),
        };
        let settings = Settings {
            host: host.trim_matches(['[', ']']).to_owned(),
            port: port(keys::PORT)?,
            mount_port: port("mount_port")?,
            user: number("uid", user)?,
            group: number("gid", group)?,
        };
        let versions: &[Version] = match request.get("version") {
            "4.1" => &[Version::V41],
            "4.0" => &[Version::V40],
            "3" => &[Version::V3],
            _ => &[Version::V41, Version::V3],
        };
        let start = folder.resolve(request.get(keys::PATH).trim_start_matches('/'));
        let session = Session::connect(settings, versions, &start)?;
        Ok(Box::new(fs::NfsFs::new(session, start)))
    }
}

ferro_plugin::export_plugin!(NfsPlugin);
