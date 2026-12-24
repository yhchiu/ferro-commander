//! The answers of the server.

use crate::sign::days;
use ferro_plugin::vfs::{VfsError, names};
use roxmltree::{Document, Node};

/// Files and folders, or a part of them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub files: Vec<Object>,
    /// Beginnings that several files have in common. They end with a slash.
    pub folders: Vec<String>,
    /// Where the next page begins, if there is one.
    pub next: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Object {
    /// In the encoding of [`names`], like everything here.
    pub key: String,
    pub size: u64,
    pub modified: Option<i64>,
    /// The kind of storage, or empty for the usual one.
    pub class: String,
}

/// What the server has against a request.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Complaint {
    pub code: String,
    pub message: String,
    /// The right one, if the server tells it.
    pub region: Option<String>,
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    // Not every server uses the namespace of Amazon.
    node.children()
        .find(|child| child.tag_name().name() == name)
}

fn text<'a>(node: Node<'a, 'a>, name: &str) -> &'a str {
    child(node, name)
        .and_then(|node| node.text())
        .unwrap_or_default()
}

fn parse<'a>(text: &'a str, root: &str) -> Result<Document<'a>, VfsError> {
    let wrong = |reason: String| VfsError::other(format!("the server does not speak S3: {reason}"));
    let document = Document::parse(text).map_err(|error| wrong(error.to_string()))?;
    let found = document.root_element().tag_name().name().to_owned();
    if found == root {
        Ok(document)
    } else {
        Err(wrong(found))
    }
}

/// Reads a list of files.
pub fn page(answer: &str) -> Result<Page, VfsError> {
    let document = parse(answer, "ListBucketResult")?;
    let root = document.root_element();
    let is_encoded = text(root, "EncodingType") == "url";
    let decode = |key: &str| match is_encoded {
        true => names::decode(&unescape(key)),
        false => names::decode(key.as_bytes()),
    };
    let all = |name: &'static str| {
        let nodes = root.children();
        nodes.filter(move |node| node.tag_name().name() == name)
    };
    let next = Some(text(root, "NextContinuationToken")).filter(|next| !next.is_empty());
    Ok(Page {
        files: all("Contents")
            .map(|node| Object {
                key: decode(text(node, "Key")),
                size: text(node, "Size").trim().parse().unwrap_or(0),
                modified: milliseconds(text(node, "LastModified")),
                class: Some(text(node, "StorageClass"))
                    .filter(|class| *class != "STANDARD")
                    .unwrap_or_default()
                    .to_owned(),
            })
            .collect(),
        folders: all("CommonPrefixes")
            .map(|node| decode(text(node, "Prefix")))
            .collect(),
        next: next
            .filter(|_| text(root, "IsTruncated") == "true")
            .map(str::to_owned),
    })
}

/// Reads the list of all buckets, with the time when they were created.
pub fn buckets(answer: &str) -> Result<Vec<(String, Option<i64>)>, VfsError> {
    let document = parse(answer, "ListAllMyBucketsResult")?;
    let Some(buckets) = child(document.root_element(), "Buckets") else {
        return Ok(Vec::new());
    };
    let buckets = buckets.children().filter(Node::is_element);
    let read = |node| {
        let created = milliseconds(text(node, "CreationDate"));
        (text(node, "Name").to_owned(), created)
    };
    Ok(buckets.map(read).collect())
}

/// The number of an upload that has just begun.
pub fn upload_id(answer: &str) -> Result<String, VfsError> {
    let document = parse(answer, "InitiateMultipartUploadResult")?;
    Ok(text(document.root_element(), "UploadId").to_owned())
}

/// What stands for the contents of something that was copied.
pub fn copied(answer: &str) -> Option<String> {
    let document = Document::parse(answer).ok()?;
    let tag = text(document.root_element(), "ETag");
    (!tag.is_empty()).then(|| tag.to_owned())
}

pub fn complaint(answer: &str) -> Option<Complaint> {
    let document = Document::parse(answer).ok()?;
    let root = document.root_element();
    (root.tag_name().name() == "Error").then(|| Complaint {
        code: text(root, "Code").to_owned(),
        message: text(root, "Message").trim().to_owned(),
        region: child(root, "Region").and_then(|node| node.text().map(str::to_owned)),
    })
}

/// The parts of an upload, in the right order.
pub fn parts(tags: &[String]) -> String {
    let mut text = String::from("<CompleteMultipartUpload>");
    for (index, tag) in tags.iter().enumerate() {
        let tag = tag.replace('&', "&amp;").replace('<', "&lt;");
        text += &format!(
            "<Part><PartNumber>{}</PartNumber><ETag>{tag}</ETag></Part>",
            index + 1
        );
    }
    text + "</CompleteMultipartUpload>"
}

/// Turns `%20` or `+` into a space, and so on.
fn unescape(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).filter(|_| *first == b'%');
        let hex = hex.and_then(|hex| str::from_utf8(hex).ok());
        if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            bytes.push(byte);
            rest = &tail[2..];
        } else {
            bytes.push(if *first == b'+' { b' ' } else { *first });
            rest = tail;
        }
    }
    bytes
}

/// Reads a moment such as `2009-10-12T17:50:30.123Z`.
fn milliseconds(text: &str) -> Option<i64> {
    let text = text.trim().strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let numbers = |text: &str, separator| -> Option<Vec<i64>> {
        text.split(separator)
            .map(|part| part.parse().ok())
            .collect()
    };
    let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
    let ([year, month, day], [hour, minute, second]) =
        (&numbers(date, '-')?[..], &numbers(time, ':')?[..])
    else {
        return None;
    };
    let fraction: String = fraction.chars().chain("000".chars()).take(3).collect();
    let seconds = days(*year, *month, *day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(seconds * 1000 + fraction.parse::<i64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read() {
        let answer = r#"<?xml version="1.0" encoding="UTF-8"?>
            <ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>b</Name>
            <Prefix>dir%2F</Prefix><Delimiter>%2F</Delimiter><EncodingType>url</EncodingType>
            <IsTruncated>true</IsTruncated><NextContinuationToken>a%2F+</NextContinuationToken>
            <Contents><Key>dir/%E4%B8%AD+%2B%25.txt</Key><Size>42</Size>
            <LastModified>2009-10-12T17:50:30.120Z</LastModified><StorageClass>GLACIER_IR</StorageClass></Contents>
            <Contents><Key>dir%2Fb%20c</Key><Size>0</Size><StorageClass>STANDARD</StorageClass></Contents>
            <CommonPrefixes><Prefix>dir/sub/</Prefix></CommonPrefixes></ListBucketResult>"#;
        let page = page(answer).unwrap();
        let object = |key: &str, size, modified, class: &str| Object {
            key: key.into(),
            size,
            modified,
            class: class.into(),
        };
        assert_eq!(
            page.files[0],
            object("dir/中 +%.txt", 42, Some(1_255_369_830_120), "GLACIER_IR")
        );
        assert_eq!(page.files[1], object("dir/b c", 0, None, ""));
        assert_eq!(page.folders, ["dir/sub/"]);
        assert_eq!(page.next.as_deref(), Some("a%2F+"));
    }

    #[test]
    fn names_that_are_not_encoded_stay() {
        let answer = "<ListBucketResult><IsTruncated>false</IsTruncated>
            <NextContinuationToken>x</NextContinuationToken>
            <Contents><Key>a+b%20</Key><Size>1</Size></Contents></ListBucketResult>";
        let page = page(answer).unwrap();
        assert_eq!(page.files[0].key, "a+b%20");
        assert_eq!(page.next, None);
    }

    #[test]
    fn buckets_are_read() {
        let answer = "<ListAllMyBucketsResult><Owner><ID>1</ID></Owner><Buckets><Bucket>
            <Name>one</Name><CreationDate>1970-01-02T00:00:00Z</CreationDate></Bucket>
            <Bucket><Name>two</Name></Bucket></Buckets></ListAllMyBucketsResult>";
        let expected = [
            ("one".to_owned(), Some(86_400_000)),
            ("two".to_owned(), None),
        ];
        assert_eq!(buckets(answer).unwrap(), expected);
        assert_eq!(buckets("<ListAllMyBucketsResult/>").unwrap(), []);
        assert!(buckets("<html><body>Welcome</body></html>").is_err());
        assert!(page("").is_err());
    }

    #[test]
    fn complaints_are_read() {
        let answer = "<Error><Code>AuthorizationHeaderMalformed</Code><Message>no </Message>
            <Region>garage</Region></Error>";
        let complaint = complaint(answer).unwrap();
        assert_eq!(complaint.code, "AuthorizationHeaderMalformed");
        assert_eq!(complaint.message, "no");
        assert_eq!(complaint.region.as_deref(), Some("garage"));
        assert_eq!(super::complaint("<html/>"), None);
        assert_eq!(
            copied("<CopyPartResult><ETag>\"x\"</ETag></CopyPartResult>").unwrap(),
            "\"x\""
        );
    }

    #[test]
    fn parts_have_numbers() {
        let text = parts(&["\"a\"".into(), "b&".into()]);
        let document = Document::parse(&text).unwrap();
        let numbers = document
            .descendants()
            .filter(|node| node.has_tag_name("PartNumber"));
        assert_eq!(
            numbers.filter_map(|node| node.text()).collect::<Vec<_>>(),
            ["1", "2"]
        );
        assert!(text.contains("<ETag>b&amp;</ETag>"), "{text}");
    }
}
