//! Plugin for WebDAV, which Nextcloud and many other servers offer.

mod files;
mod fs;
mod session;
mod xml;

use ferro_plugin::{
    ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, VPath, Vfs, VfsError, names},
};
use reqwest::Url;
use session::{Session, Settings};

struct WebDavPlugin;

impl Plugin for WebDavPlugin {
    fn manifest() -> Manifest {
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        let schemes = ["https", "http", "webdavs", "webdav", "davs", "dav"];
        Manifest {
            id: "webdav".into(),
            name: text("WebDAV", "WebDAV"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: schemes.map(Into::into).into(),
            fields: vec![
                Field::new(
                    keys::HOST,
                    text(
                        "Address (http:// for no encryption)",
                        "位址（http:// 為不加密）",
                    ),
                    FieldKind::Text,
                )
                .required(),
                Field::new(keys::PATH, text("Folder", "資料夾"), FieldKind::Text),
                Field::new(keys::USER, text("User", "使用者"), FieldKind::Text),
                Field::new(
                    keys::PASSWORD,
                    text("Password", "密碼"),
                    FieldKind::Password,
                ),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number).advanced(),
            ],
            asks_for_password: true,
            uses_proxy: true,
            ..Manifest::default()
        }
    }

    fn connect(request: &ConnectRequest, user: &dyn User) -> Result<Box<dyn Vfs>> {
        let base = address(request)?;
        let settings = Settings {
            user: request.get(keys::USER).to_owned(),
            password: request.raw(keys::PASSWORD).to_owned(),
            trusted_certificate: request.get(keys::TRUSTED_CERTIFICATE).to_owned(),
            proxy: request.get(keys::PROXY).to_owned(),
        };
        let (session, root) = Session::connect(base, settings, user)?;
        Ok(Box::new(fs::WebDavFs::new(session, &root)))
    }
}

/// Puts the parts of the form together. The first field may hold a complete address.
fn address(request: &ConnectRequest) -> Result<Url> {
    let text = request.get(keys::HOST);
    let (scheme, rest) = text.split_once("://").unwrap_or(("https", text));
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" | "webdav" | "dav" => "http",
        "https" | "webdavs" | "davs" => "https",
        _ => return Err(VfsError::other(format!("{scheme:?} is not WebDAV"))),
    };
    let (server, folder) = match rest.find('/') {
        Some(slash) => rest.split_at(slash),
        None => (rest, ""),
    };
    // IPv6 addresses have colons of their own, and need brackets then.
    let is_bare_ipv6 = server.matches(':').count() > 1 && !server.contains('[');
    let server = if is_bare_ipv6 {
        format!("[{server}]")
    } else {
        server.to_owned()
    };
    let folder = VPath::new(&names::decode(&xml::decode(folder)));
    let folder = folder.resolve(request.get(keys::PATH).trim_start_matches('/'));
    let folder = session::encode(folder.as_str());
    let url = format!("{scheme}://{server}{}/", folder.trim_end_matches('/'));
    let failed = |reason: String| VfsError::other(format!("{text:?} is no address: {reason}"));
    let mut url = Url::parse(&url).map_err(|error| failed(error.to_string()))?;
    if !request.get(keys::PORT).is_empty() {
        let _ = url.set_port(Some(request.port(443)?));
    }
    // The user has a field of its own.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Ok(url)
}

ferro_plugin::export_plugin!(WebDavPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_put_together() {
        let cases = [
            ("nas.example", "", "", "https://nas.example/"),
            (
                "http://nas.example",
                "/dav",
                "8080",
                "http://nas.example:8080/dav/",
            ),
            (
                "dav://nas.example:81/a%20b/",
                "",
                "",
                "http://nas.example:81/a%20b/",
            ),
            (
                "https://nas.example/a",
                "b 中",
                "",
                "https://nas.example/a/b%20%E4%B8%AD/",
            ),
            ("2001:db8::1", "", "", "https://[2001:db8::1]/"),
            ("[2001:db8::1]:444", "", "", "https://[2001:db8::1]:444/"),
            ("https://me@nas.example/", "", "", "https://nas.example/"),
        ];
        for (host, path, port, expected) in cases {
            let mut request = ConnectRequest::default();
            for (key, value) in [(keys::HOST, host), (keys::PATH, path), (keys::PORT, port)] {
                request.values.insert(key.into(), value.into());
            }
            assert_eq!(address(&request).unwrap().as_str(), expected);
        }
        let mut request = ConnectRequest::default();
        request
            .values
            .insert(keys::HOST.into(), "ftp://nas.example".into());
        assert!(address(&request).is_err());
    }
}
