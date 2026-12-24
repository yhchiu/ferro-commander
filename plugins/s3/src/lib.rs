//! Plugin for storage that is compatible with Amazon S3, which many companies offer and
//! many servers for the own network too.

mod client;
mod fs;
mod objects;
mod sign;
mod upload;
mod xml;

use client::{Client, Place, Settings, Style};
use ferro_plugin::{
    Choice, ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{Result, VPath, Vfs, VfsError},
};
use objects::Limits;
use reqwest::Url;
use sign::Login;

const REGION: &str = "region";
const STYLE: &str = "style";

struct S3Plugin;

fn text(english: &str, chinese: &str) -> Text {
    Text::new(english).with("zh-TW", chinese)
}

impl Plugin for S3Plugin {
    fn manifest() -> Manifest {
        // The last ones usually mean something else.
        let schemes = ["s3+https", "s3+http", "s3", "https", "http"];
        Manifest {
            id: "s3".into(),
            name: text("S3", "S3"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: schemes.map(Into::into).into(),
            fields: vec![
                Field::new(
                    keys::HOST,
                    text("Address (empty for Amazon)", "位址（留空為 Amazon）"),
                    FieldKind::Text,
                ),
                Field::new(
                    keys::PATH,
                    text("Bucket and folder", "儲存桶與資料夾"),
                    FieldKind::Text,
                ),
                Field::new(keys::USER, text("Access key", "存取金鑰"), FieldKind::Text),
                Field::new(
                    keys::PASSWORD,
                    text("Secret key", "私密金鑰"),
                    FieldKind::Password,
                ),
                Field::new(keys::PORT, text("Port", "連接埠"), FieldKind::Number).advanced(),
                Field::new(
                    REGION,
                    text("Region, or empty to find out", "區域，留空會自動偵測"),
                    FieldKind::Text,
                )
                .advanced(),
                Field::new(
                    STYLE,
                    text("Bucket in the address", "儲存桶在位址中的位置"),
                    FieldKind::Choice {
                        options: vec![
                            Choice::new("auto", text("Automatic", "自動")),
                            Choice::new("host", text("Before the server", "在伺服器名稱前")),
                            Choice::new("path", text("In the path", "在路徑中")),
                        ],
                    },
                )
                .default_value("auto")
                .advanced(),
            ],
            uses_proxy: true,
            ..Manifest::default()
        }
    }

    fn connect(request: &ConnectRequest, _: &dyn User) -> Result<Box<dyn Vfs>> {
        Ok(Box::new(open(request, Limits::default())?))
    }
}

fn open(request: &ConnectRequest, limits: Limits) -> Result<fs::S3Fs> {
    let (server, root) = address(request)?;
    let user = request.get(keys::USER);
    let client = Client::new(Settings {
        server,
        style: match request.get(STYLE) {
            "host" => Style::Host,
            "path" => Style::Path,
            _ => Style::Automatic,
        },
        login: (!user.is_empty()).then(|| Login {
            key: user.to_owned(),
            // There are no spaces around it, but often some that were copied with it.
            secret: request.get(keys::PASSWORD).to_owned(),
        }),
        region: request.get(REGION).to_owned(),
        trusted_certificate: request.get(keys::TRUSTED_CERTIFICATE).to_owned(),
        proxy: request.get(keys::PROXY).to_owned(),
    })?;
    let fs = fs::S3Fs::new(client, root, limits);
    fs.greet()?;
    Ok(fs)
}

/// The server, which is `None` for Amazon, with the bucket and the folder. The first
/// field may hold a complete address.
fn address(request: &ConnectRequest) -> Result<(Option<Url>, Place)> {
    let text = request.get(keys::HOST);
    let (scheme, rest) = text.split_once("://").unwrap_or(("https", text));
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = format!("/{path}");
    let (scheme, server, path) = match scheme.to_ascii_lowercase().as_str() {
        // The bucket is where the server is for others.
        "s3" => ("", "", format!("/{server}{path}")),
        "https" | "s3+https" => ("https", server, path),
        "http" | "s3+http" => ("http", server, path),
        _ => return Err(VfsError::other(format!("{scheme:?} is not S3"))),
    };
    let path = VPath::new(&path).resolve(request.get(keys::PATH).trim_start_matches('/'));
    let path = path.as_str().trim_start_matches('/');
    let (bucket, key) = path.split_once('/').unwrap_or((path, ""));
    let place = Place {
        bucket: bucket.to_owned(),
        key: key.to_owned(),
    };
    if server.is_empty() {
        return Ok((None, place));
    }
    // IPv6 addresses have colons of their own, and need brackets then.
    let is_bare_ipv6 = server.matches(':').count() > 1 && !server.contains('[');
    let server = if is_bare_ipv6 {
        format!("[{server}]")
    } else {
        server.to_owned()
    };
    let failed = |reason: String| VfsError::other(format!("{text:?} is no address: {reason}"));
    let url = Url::parse(&format!("{scheme}://{server}/"));
    let mut url = url.map_err(|error| failed(error.to_string()))?;
    if !request.get(keys::PORT).is_empty() {
        let _ = url.set_port(Some(request.port(443)?));
    }
    // The user has a field of its own.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Ok((Some(url), place))
}

ferro_plugin::export_plugin!(S3Plugin);

#[cfg(test)]
mod tests {
    use super::*;

    fn read(values: &[(&str, &str)]) -> (String, String) {
        let mut request = ConnectRequest::default();
        for (key, value) in values {
            request.values.insert(key.to_string(), value.to_string());
        }
        let (server, place) = address(&request).unwrap();
        let server = server.map(|url| url.to_string()).unwrap_or_default();
        (server, format!("{}|{}", place.bucket, place.key))
    }

    #[test]
    fn addresses_are_understood() {
        let read = |host, path, port| {
            let (server, place) = read(&[("host", host), ("path", path), ("port", port)]);
            format!("{server} {place}")
        };
        assert_eq!(read("", "", ""), " |");
        assert_eq!(read("", " /bucket/a b/ ", ""), " bucket|a b");
        assert_eq!(read("s3://bucket", "/folder", ""), " bucket|folder");
        let expected = "https://files.example/ bucket|folder";
        assert_eq!(read("files.example", "bucket/folder", ""), expected);
        assert_eq!(
            read("https://files.example/bucket", "folder/", ""),
            expected
        );
        assert_eq!(
            read("s3+https://files.example/bucket/", "/folder", ""),
            expected
        );
        assert_eq!(
            read("http://files.example", "", "9000"),
            "http://files.example:9000/ |"
        );
        assert_eq!(
            read("files.example:9000", "", ""),
            "https://files.example:9000/ |"
        );
        assert_eq!(
            read("2001:db8::1", "b", "9000"),
            "https://[2001:db8::1]:9000/ b|"
        );
    }

    #[test]
    fn other_addresses_are_refused() {
        for host in ["ftp://files.example", "files example"] {
            let mut request = ConnectRequest::default();
            request.values.insert(keys::HOST.into(), host.into());
            assert!(address(&request).is_err(), "{host}");
        }
    }
}
