//! The XML documents that WebDAV adds to HTTP.

use ferro_plugin::vfs::{Entry, Kind, names};
use roxmltree::{Document, Node};
use std::time::UNIX_EPOCH;

const DAV: &str = "DAV:";
/// Properties of ownCloud and Nextcloud.
const OWNCLOUD: &str = "http://owncloud.org/ns";

/// Asks for everything that is shown in a list.
pub const LIST: &str = concat!(
    r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop>"#,
    "<d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:creationdate/>",
    "</d:prop></d:propfind>"
);
/// Asks for what the server can do.
pub const ABILITIES: &str = concat!(
    r#"<?xml version="1.0" encoding="utf-8"?>"#,
    r#"<d:propfind xmlns:d="DAV:" xmlns:o="http://owncloud.org/ns"><d:prop>"#,
    "<d:resourcetype/><d:quota-available-bytes/><d:quota-used-bytes/><o:permissions/>",
    "</d:prop></d:propfind>"
);

/// Sets the time of a file the way ownCloud and Nextcloud understand it.
pub fn set_modified(seconds: i64) -> String {
    format!(
        "{}<d:lastmodified>{seconds}</d:lastmodified>{}",
        r#"<?xml version="1.0" encoding="utf-8"?><d:propertyupdate xmlns:d="DAV:"><d:set><d:prop>"#,
        "</d:prop></d:set></d:propertyupdate>"
    )
}

/// One item that a server tells about.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// The decoded path on the server, without a slash at the end.
    path: Vec<u8>,
    pub is_folder: bool,
    size: u64,
    modified: Option<i64>,
    created: Option<i64>,
    pub quota_available: Option<i64>,
    pub quota_used: Option<i64>,
    pub is_owncloud: bool,
    /// The first status that is not a success.
    pub refusal: Option<u16>,
}

impl Item {
    fn name(&self) -> &[u8] {
        let start = self.path.iter().rposition(|&byte| byte == b'/');
        &self.path[start.map_or(0, |slash| slash + 1)..]
    }

    /// Describes the item, under its own name unless another one is given.
    pub fn entry(&self, name: Option<&str>) -> Entry {
        let name = name.map_or_else(|| names::decode(self.name()), str::to_owned);
        let kind = if self.is_folder {
            Kind::Dir
        } else {
            Kind::File
        };
        Entry {
            size: self.size,
            modified: self.modified,
            created: self.created,
            ..Entry::new(name, kind)
        }
    }
}

/// Turns `%20` into a space, and so on.
pub fn decode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).filter(|_| *first == b'%');
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    bytes
}

/// The decoded path of a link, which may be a complete address.
fn path_of(link: &str) -> Vec<u8> {
    let path = match link.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("/", |slash| &rest[slash..]),
        None => link,
    };
    let mut path = decode(path);
    while path.len() > 1 && path.last() == Some(&b'/') {
        path.pop();
    }
    path
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children()
        .find(|child| child.has_tag_name((DAV, name)))
}

/// The number in a line such as `HTTP/1.1 404 Not Found`.
fn status(node: Node) -> Option<u16> {
    let line = child(node, "status")?.text()?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Reads the answer about one or more items.
pub fn items(text: &str) -> Result<Vec<Item>, roxmltree::Error> {
    let document = Document::parse(text)?;
    let responses = document
        .root_element()
        .children()
        .filter(|node| node.has_tag_name((DAV, "response")));
    let is_failure = |status: &u16| *status >= 300;
    let mut items = Vec::new();
    for response in responses {
        let link = child(response, "href").and_then(|link| link.text());
        let mut item = Item {
            path: path_of(link.unwrap_or_default().trim()),
            refusal: status(response).filter(is_failure),
            ..Item::default()
        };
        let parts = response
            .children()
            .filter(|node| node.has_tag_name((DAV, "propstat")));
        for part in parts {
            if let Some(refusal) = status(part).filter(is_failure) {
                item.refusal.get_or_insert(refusal);
                continue;
            }
            let Some(properties) = child(part, "prop") else {
                continue;
            };
            for property in properties.children().filter(Node::is_element) {
                let text = property.text().unwrap_or_default().trim();
                let tag = property.tag_name();
                match (tag.namespace(), tag.name()) {
                    (Some(DAV), "resourcetype") => {
                        item.is_folder = child(property, "collection").is_some();
                    }
                    (Some(DAV), "getcontentlength") => item.size = text.parse().unwrap_or(0),
                    (Some(DAV), "getlastmodified") => item.modified = milliseconds(text),
                    (Some(DAV), "creationdate") => item.created = created(text),
                    (Some(DAV), "quota-available-bytes") => {
                        item.quota_available = text.parse().ok()
                    }
                    (Some(DAV), "quota-used-bytes") => item.quota_used = text.parse().ok(),
                    (Some(OWNCLOUD), "permissions") => item.is_owncloud = true,
                    _ => {}
                }
            }
        }
        items.push(item);
    }
    Ok(items)
}

/// Splits a list into the folder itself and what is in it. The paths may differ from
/// those that were asked for, if a proxy changes them on the way.
pub fn split(mut items: Vec<Item>) -> (Option<Item>, Vec<Item>) {
    let shortest = items
        .iter()
        .enumerate()
        .min_by_key(|(_, item)| item.path.len());
    let Some((index, _)) = shortest else {
        return (None, items);
    };
    let folder = items.swap_remove(index);
    (Some(folder), items)
}

fn milliseconds(date: &str) -> Option<i64> {
    let time = httpdate::parse_http_date(date).ok()?;
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    since.as_millis().try_into().ok()
}

/// This date has another format than the one of the last change. Nextcloud sends the
/// beginning of 1970 if it does not know.
fn created(date: &str) -> Option<i64> {
    let time: jiff::Timestamp = date.parse().ok()?;
    Some(time.as_millisecond()).filter(|time| *time != 0)
}

/// The reason that servers with SabreDAV give, such as Nextcloud.
pub fn message(text: &str) -> Option<String> {
    let document = Document::parse(text).ok()?;
    let message = document
        .descendants()
        .find(|node| node.has_tag_name(("http://sabredav.org/ns", "message")))?;
    Some(message.text()?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const APACHE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:" xmlns:ns0="DAV:">
<D:response xmlns:lp1="DAV:"><D:href>/dav/a%20b/</D:href><D:propstat><D:prop>
<lp1:resourcetype><D:collection/></lp1:resourcetype>
<lp1:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT</lp1:getlastmodified></D:prop>
<D:status>HTTP/1.1 200 OK</D:status></D:propstat>
<D:propstat><D:prop><D:getcontentlength/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status>
</D:propstat></D:response>
<D:response xmlns:lp1="DAV:"><D:href>/dav/a%20b/%E4%B8%AD%23.txt</D:href><D:propstat><D:prop>
<lp1:resourcetype/><lp1:getcontentlength>42</lp1:getcontentlength></D:prop>
<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#;

    #[test]
    fn lists_are_read() {
        let (folder, items) = split(items(APACHE).unwrap());
        let folder = folder.unwrap();
        assert!(folder.is_folder);
        assert_eq!(folder.path, b"/dav/a b");
        assert_eq!(folder.entry(None).modified, Some(784_111_777_000));
        let [file] = &items[..] else {
            panic!("{items:?}")
        };
        let entry = file.entry(None);
        assert_eq!(
            (&*entry.name, entry.kind, entry.size),
            ("中#.txt", Kind::File, 42)
        );
        assert_eq!((entry.modified, entry.created), (None, None));
    }

    #[test]
    fn dates_of_creation_have_their_own_format() {
        assert_eq!(created("1994-11-06T08:49:37Z"), Some(784_111_777_000));
        let elsewhere = created("1994-11-06T00:49:37-08:00");
        assert_eq!(elsewhere, Some(784_111_777_000));
        assert_eq!(created("1970-01-01T00:00:00+00:00"), None);
        assert_eq!(created("Sun, 06 Nov 1994 08:49:37 GMT"), None);
        let text = APACHE.replace(
            "<lp1:resourcetype/>",
            "<lp1:creationdate>1994-11-06T08:49:37Z</lp1:creationdate><lp1:resourcetype/>",
        );
        let (_, items) = split(super::items(&text).unwrap());
        assert_eq!(items[0].entry(None).created, Some(784_111_777_000));
    }

    #[test]
    fn links_can_be_complete_addresses() {
        assert_eq!(path_of("https://nas.example/dav/x/"), b"/dav/x");
        assert_eq!(path_of("https://nas.example"), b"/");
        assert_eq!(path_of("/100%25/%zz/%"), b"/100%/%zz/%");
        assert_eq!(path_of("/"), b"/");
    }

    #[test]
    fn quota_and_owncloud_are_noticed() {
        let text = r#"<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
            <d:response><d:href>/remote.php/dav/files/me/</d:href><d:propstat><d:prop>
            <d:quota-available-bytes>-3</d:quota-available-bytes>
            <d:quota-used-bytes>100</d:quota-used-bytes>
            <oc:permissions>RGDNVCK</oc:permissions></d:prop>
            <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
        let items = items(text).unwrap();
        assert_eq!(items[0].quota_available, Some(-3));
        assert_eq!(items[0].quota_used, Some(100));
        assert!(items[0].is_owncloud);
        assert_eq!(items[0].refusal, None);
    }

    #[test]
    fn servers_explain_themselves() {
        let text = r#"<d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns">
            <s:exception>Sabre\DAV\Exception\Locked</s:exception>
            <s:message>The file is locked</s:message></d:error>"#;
        assert_eq!(message(text).as_deref(), Some("The file is locked"));
        assert_eq!(message("<html><body>Oops"), None);
    }
}
