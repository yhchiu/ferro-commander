//! Checksums of files, and the files that keep them.

use crate::encoding::detect;
use encoding_rs::UTF_8;
use ferro_vfs::{ErrorKind, Result, VPath, VfsError, names};
use sha2::Digest;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Crc32,
    Md5,
    Sha1,
    Sha256,
    Sha512,
    Blake3,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Sha256,
        Kind::Sha512,
        Kind::Blake3,
        Kind::Sha1,
        Kind::Md5,
        Kind::Crc32,
    ];

    /// The way that it is written in files with checksums.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Crc32 => "CRC32",
            Kind::Md5 => "MD5",
            Kind::Sha1 => "SHA1",
            Kind::Sha256 => "SHA256",
            Kind::Sha512 => "SHA512",
            Kind::Blake3 => "BLAKE3",
        }
    }

    /// What the names of files with such checksums end with.
    pub fn ending(self) -> &'static str {
        match self {
            Kind::Crc32 => "sfv",
            Kind::Md5 => "md5",
            Kind::Sha1 => "sha1",
            Kind::Sha256 => "sha256",
            Kind::Sha512 => "sha512",
            Kind::Blake3 => "b3",
        }
    }

    fn digits(self) -> usize {
        match self {
            Kind::Crc32 => 8,
            Kind::Md5 => 32,
            Kind::Sha1 => 40,
            Kind::Sha256 | Kind::Blake3 => 64,
            Kind::Sha512 => 128,
        }
    }

    /// Finds one by names such as `SHA256`, `SHA-256` and `SHA2-256`.
    fn by_name(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_uppercase().replace('-', "");
        let name = match name.as_str() {
            "SHA2256" => "SHA256",
            "SHA2512" => "SHA512",
            name => name,
        };
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The ones that a value can belong to.
    pub fn of_value(value: &str) -> Vec<Self> {
        let is_number = value.bytes().all(|byte| byte.is_ascii_hexdigit());
        let kinds = Kind::ALL.into_iter();
        kinds
            .filter(|kind| is_number && kind.digits() == value.len())
            .collect()
    }
}

#[derive(Clone)]
enum State {
    Crc32(crc32fast::Hasher),
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha512(sha2::Sha512),
    Blake3(Box<blake3::Hasher>),
}

/// Calculates one checksum or several at once.
#[derive(Clone)]
pub struct Hasher(Vec<State>);

impl Hasher {
    pub fn new(kinds: &[Kind]) -> Self {
        let states = kinds.iter().map(|kind| match kind {
            Kind::Crc32 => State::Crc32(crc32fast::Hasher::new()),
            Kind::Md5 => State::Md5(md5::Md5::new()),
            Kind::Sha1 => State::Sha1(sha1::Sha1::new()),
            Kind::Sha256 => State::Sha256(sha2::Sha256::new()),
            Kind::Sha512 => State::Sha512(sha2::Sha512::new()),
            Kind::Blake3 => State::Blake3(Box::default()),
        });
        Self(states.collect())
    }

    pub fn update(&mut self, data: &[u8]) {
        for state in &mut self.0 {
            match state {
                State::Crc32(state) => state.update(data),
                State::Md5(state) => state.update(data),
                State::Sha1(state) => state.update(data),
                State::Sha256(state) => state.update(data),
                State::Sha512(state) => state.update(data),
                State::Blake3(state) => {
                    state.update(data);
                }
            }
        }
    }

    /// The checksums in the order of their kinds.
    pub fn finish(self) -> Vec<String> {
        let values = self.0.into_iter().map(|state| match state {
            State::Crc32(state) => hexadecimal(&state.finalize().to_be_bytes()),
            State::Md5(state) => hexadecimal(&state.finalize()),
            State::Sha1(state) => hexadecimal(&state.finalize()),
            State::Sha256(state) => hexadecimal(&state.finalize()),
            State::Sha512(state) => hexadecimal(&state.finalize()),
            State::Blake3(state) => hexadecimal(state.finalize().as_bytes()),
        });
        values.collect()
    }
}

fn hexadecimal(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// What a file with checksums tells about another file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The path of the file, relative to the folder of the list. There is another one if
    /// it is unclear how the list is encoded.
    pub files: Vec<String>,
    /// What the checksum may be, because some look the same.
    pub kinds: Vec<Kind>,
    /// In lower case.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct List {
    pub claims: Vec<Claim>,
    /// Numbers of lines that make no sense, starting with one.
    pub unclear: Vec<usize>,
}

/// Whether a file is likely to have checksums of others.
pub fn is_list(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".txt").unwrap_or(&name);
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let has_ending = Kind::ALL.iter().any(|kind| kind.ending() == ending);
    let is_named = |word: &str| name.ends_with(word);
    has_ending || ending == "blake3" || ["sums", "checksum"].into_iter().any(is_named)
}

/// Reads a file with checksums, which can have been made by the usual tools of any
/// system. `name` is the name of this file.
pub fn read_list(name: &str, data: &[u8]) -> List {
    let (encoding, mark) = detect(data);
    let bytes = names::decode(&data[mark..]);
    if encoding == UTF_8 {
        return Reader::new(name, true).read(&bytes);
    }
    let (text, _) = encoding.decode_without_bom_handling(&data[mark..]);
    let mut list = Reader::new(name, true).read(&text);
    // The names may have been written as the bytes that they are on the drive.
    let other = Reader::new(name, false).read(&bytes);
    if other.claims.len() == list.claims.len() {
        for (claim, other) in list.claims.iter_mut().zip(other.claims) {
            claim.files.extend(other.files);
            claim.files.dedup();
        }
    }
    list
}

struct Reader<'a> {
    /// The name of the list.
    name: &'a str,
    /// What the name of the list says about it.
    hint: Option<Kind>,
    /// Whether these are checksums that nobody here knows.
    is_foreign: bool,
    /// Whether paths can be those of Windows.
    has_backslashes: bool,
}

impl<'a> Reader<'a> {
    fn new(name: &'a str, has_backslashes: bool) -> Self {
        let lower = name.to_ascii_lowercase();
        let ending = lower.rsplit_once('.').map_or("", |(_, ending)| ending);
        let hint = Kind::ALL.into_iter().find(|kind| {
            kind.ending() == ending || lower.contains(&kind.name().to_ascii_lowercase())
        });
        Self {
            name,
            hint: hint.or(lower.starts_with("b3sum").then_some(Kind::Blake3)),
            is_foreign: lower.contains("blake2") || lower.starts_with("b2") || ending == "b2",
            has_backslashes,
        }
    }

    fn read(&self, text: &str) -> List {
        let mut list = List::default();
        let mut is_header = false;
        for (number, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            // Some lists are signed.
            match line {
                "-----BEGIN PGP SIGNED MESSAGE-----" => is_header = true,
                "-----BEGIN PGP SIGNATURE-----" => break,
                _ => {}
            }
            if line.trim().is_empty() {
                is_header = false;
            } else if !is_header && !line.starts_with([';', '#']) {
                match self.line(line) {
                    Some(claim) => list.claims.push(claim),
                    None => list.unclear.push(number + 1),
                }
            }
        }
        list
    }

    fn line(&self, line: &str) -> Option<Claim> {
        let (is_escaped, line) = match line.strip_prefix('\\') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (file, kinds, value) = match tagged(line) {
            Some((file, kind, value)) => (file, vec![kind], value),
            None => {
                let parts = if self.hint == Some(Kind::Crc32) {
                    value_last(line).or_else(|| value_first(line))
                } else {
                    // A name can look like the shortest of checksums.
                    let first = value_first(line).filter(|(_, value)| value.len() > 8);
                    let first = first.or_else(|| value_last(line));
                    first.or_else(|| value_first(line))
                };
                let (file, value) = parts.or_else(|| self.only_value(line))?;
                (file, self.kinds(value)?, value)
            }
        };
        Some(Claim {
            files: vec![self.path(file, is_escaped)],
            kinds,
            value: value.to_ascii_lowercase(),
        })
    }

    /// Finds out what a value is that does not tell it.
    fn kinds(&self, value: &str) -> Option<Vec<Kind>> {
        let kinds = Kind::of_value(value);
        match self.hint {
            _ if self.is_foreign || kinds.is_empty() => None,
            Some(hint) if kinds.contains(&hint) => Some(vec![hint]),
            _ => Some(kinds),
        }
    }

    /// The checksum of the file that the list is named after.
    fn only_value<'t>(&self, line: &'t str) -> Option<(&'a str, &'t str)> {
        let value = line.trim();
        let (file, _) = self.name.rsplit_once('.')?;
        (!Kind::of_value(value).is_empty() && !file.is_empty()).then_some((file, value))
    }

    fn path(&self, text: &str, is_escaped: bool) -> String {
        if is_escaped {
            let mut path = String::with_capacity(text.len());
            let mut letters = text.chars();
            while let Some(letter) = letters.next() {
                path.push(match (letter, letters.clone().next()) {
                    ('\\', Some(next @ ('n' | 'r' | '\\'))) => {
                        letters.next();
                        match next {
                            'n' => '\n',
                            'r' => '\r',
                            other => other,
                        }
                    }
                    _ => letter,
                });
            }
            return path;
        }
        let mut path = text.to_owned();
        if self.has_backslashes && !path.contains('/') {
            path = path.replace('\\', "/");
        }
        let has_drive = matches!(path.as_bytes(), [a, b':', b'/', ..] if a.is_ascii_alphabetic());
        if has_drive { format!("/{path}") } else { path }
    }
}

/// Reads lines such as `SHA256 (name) = value`.
fn tagged(line: &str) -> Option<(&str, Kind, &str)> {
    let (kind, rest) = line.split_once('(')?;
    let kind = Kind::by_name(kind)?;
    let (file, value) = rest.rsplit_once(')')?;
    let value = value.trim_start().strip_prefix('=')?.trim();
    Kind::of_value(value)
        .contains(&kind)
        .then_some((file, kind, value))
}

/// Reads lines such as `value  name` and `value *name`.
fn value_first(line: &str) -> Option<(&str, &str)> {
    let (value, rest) = line.split_once([' ', '\t'])?;
    let file = rest.strip_prefix([' ', '\t', '*']).unwrap_or(rest);
    (!Kind::of_value(value).is_empty() && !file.is_empty()).then_some((file, value))
}

/// Reads lines such as `name value`.
fn value_last(line: &str) -> Option<(&str, &str)> {
    let (file, value) = line.trim_end().rsplit_once([' ', '\t'])?;
    let file = file.trim_end();
    // With a kind of checksum that nobody here knows.
    let is_tagged = file.ends_with('=') && file.contains('(');
    let is_clear = !is_tagged && !file.is_empty();
    (is_clear && !Kind::of_value(value).is_empty()).then_some((file, value))
}

/// Writes a list that other tools can read as well. `sums` are paths relative to the
/// folder of the list, and their checksums.
pub fn write_list(kind: Kind, sums: &[(String, String)]) -> Result<Vec<u8>> {
    let mut text = String::new();
    for (file, value) in sums {
        let is_special = file.contains(['\n', '\r']);
        if kind != Kind::Crc32 {
            let is_special = is_special || file.contains('\\');
            let (mark, file) = match is_special {
                true => ("\\", escape(file)),
                false => ("", file.clone()),
            };
            let _ = writeln!(text, "{mark}{value}  {file}");
        } else if is_special {
            let message = "such names cannot be written into this kind of file";
            return Err(VfsError::new(ErrorKind::InvalidName, message));
        } else {
            // Comments start with such characters.
            let mark = if file.starts_with([';', '#']) {
                "./"
            } else {
                ""
            };
            let _ = writeln!(text, "{mark}{file} {}", value.to_ascii_uppercase());
        }
    }
    Ok(names::encode(&text))
}

fn escape(file: &str) -> String {
    let file = file.replace('\\', "\\\\");
    file.replace('\n', "\\n").replace('\r', "\\r")
}

/// The folder that all items are in.
pub fn common_folder(items: &[VPath]) -> VPath {
    let mut folders = items.iter().filter_map(VPath::parent);
    let mut common = folders.next().unwrap_or_else(VPath::root);
    for folder in folders {
        while !folder.starts_with(&common) {
            common = common.parent().unwrap_or_else(VPath::root);
        }
    }
    common
}

/// The way from a folder to a file.
pub fn relative(folder: &VPath, file: &VPath) -> String {
    let common = folder.segments().zip(file.segments());
    let common = common.take_while(|(a, b)| a == b).count();
    let up = folder.segments().skip(common).map(|_| "..");
    let parts: Vec<_> = up.chain(file.segments().skip(common)).collect();
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(kind: Kind, data: &[u8]) -> String {
        let mut hasher = Hasher::new(&[kind]);
        // In pieces, as if it came from a file.
        for piece in data.chunks(1000) {
            hasher.update(piece);
        }
        hasher.finish().remove(0)
    }

    /// From the documents that describe the algorithms.
    #[test]
    fn checksums_are_right() {
        let long: Vec<u8> = (0..1025_u32).map(|i| (i % 251) as u8).collect();
        let vectors: [(Kind, &[u8], &str); 14] = [
            (Kind::Crc32, b"", "00000000"),
            (Kind::Crc32, b"123456789", "cbf43926"),
            (Kind::Md5, b"", "d41d8cd98f00b204e9800998ecf8427e"),
            (
                Kind::Md5,
                b"message digest",
                "f96b697d7cb7938d525a2f31aaf161d0",
            ),
            (Kind::Sha1, b"", "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            (
                Kind::Sha1,
                b"abc",
                "a9993e364706816aba3e25717850c26c9cd0d89d",
            ),
            (
                Kind::Sha256,
                b"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                Kind::Sha256,
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                Kind::Sha256,
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
            (
                Kind::Sha512,
                b"",
                "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
                 47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e",
            ),
            (
                Kind::Sha512,
                b"abc",
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                 2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
            (
                Kind::Blake3,
                b"",
                "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            ),
            (
                Kind::Blake3,
                &[0],
                "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213",
            ),
            (
                Kind::Blake3,
                &long,
                "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444",
            ),
        ];
        for (kind, data, expected) in vectors {
            assert_eq!(hash(kind, data), expected, "{kind:?} of {}", data.len());
        }
        let mut both = Hasher::new(&[Kind::Md5, Kind::Crc32]);
        both.update(b"123456789");
        let expected = ["25f9e794323b453885f5181f1b624d0b", "cbf43926"];
        assert_eq!(both.finish(), expected);
    }

    const MD5: &str = "d41d8cd98f00b204e9800998ecf8427e";
    const SHA1: &str = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
    const SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    /// Files, kinds and values of a list, in one line each.
    fn read(name: &str, text: impl AsRef<[u8]>) -> Vec<String> {
        let list = read_list(name, text.as_ref());
        let claims = list.claims.iter().map(|claim| {
            let kinds: Vec<_> = claim.kinds.iter().map(|kind| kind.name()).collect();
            format!("{}:{}", claim.files.join("|"), kinds.join("|"))
        });
        let unclear = list.unclear.iter().map(|line| format!("line {line}"));
        claims.chain(unclear).collect()
    }

    #[test]
    fn lists_of_all_usual_tools_are_read() {
        let text = format!("{MD5}  a.txt\n{MD5} *folder/b c.txt\r\n\n# {MD5}  not this\n");
        assert_eq!(read("MD5SUMS", text), ["a.txt:MD5", "folder/b c.txt:MD5"]);
        let text = format!(
            "SHA256 (a (1).txt) = {SHA256}\nSHA1(b)= {SHA1}\nSHA2-256(c)= {}\nBLAKE3 (d) = {SHA256}",
            SHA256.to_uppercase()
        );
        let expected = ["a (1).txt:SHA256", "b:SHA1", "c:SHA256", "d:BLAKE3"];
        assert_eq!(read("CHECKSUM", &text), expected);
        assert_eq!(read_list("x", text.as_bytes()).claims[2].value, SHA256);
        let text = "; made by a tool\r\nmy file.bin CBF43926\r\ndeadbeef 00000000\r\n";
        assert_eq!(read("x.sfv", text), ["my file.bin:CRC32", "deadbeef:CRC32"]);
        assert_eq!(read("x.txt", "cbf43926  a.bin"), ["a.bin:CRC32"]);
        // Only the checksum, for the file that the list is named after.
        assert_eq!(
            read("disk.iso.sha256", format!("{SHA256}\n")),
            ["disk.iso:SHA256"]
        );
        let text = format!("{SHA256}  a");
        assert_eq!(read("list.txt", &text), ["a:SHA256|BLAKE3"]);
        assert_eq!(read("list.b3", &text), ["a:BLAKE3"]);
        assert_eq!(read("a.sha256", &text), ["a:SHA256"]);
    }

    #[test]
    fn signed_lists_are_read() {
        let text = format!(
            "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\n{SHA256}  a.iso\n\
             -----BEGIN PGP SIGNATURE-----\n\niQIzBAEB\n-----END PGP SIGNATURE-----\n"
        );
        assert_eq!(read("SHA256SUMS", text), ["a.iso:SHA256"]);
    }

    #[test]
    fn lines_without_sense_are_found() {
        let text = format!(
            "{MD5}  a\nhello\n{}  b\n{MD5}\nSHA3-256 (c) = {SHA256}",
            &MD5[1..]
        );
        let expected = ["a:MD5", "line 2", "line 3", "line 4", "line 5"];
        assert_eq!(read("MD5SUMS", text), expected);
        // They look like others, but are not the same.
        let text = format!("{SHA256}{SHA256}  a");
        assert_eq!(read("B2SUMS", &text), ["line 1"]);
        assert_eq!(read("SHA512SUMS", &text), ["a:SHA512"]);
        assert_eq!(read_list("x.md5", b""), List::default());
    }

    #[test]
    fn paths_of_other_systems_are_understood() {
        let text = format!("{MD5} *folder\\a.txt\n{MD5} *C:\\b.txt\n\\{MD5}  c\\\\d\\ne");
        assert_eq!(
            read("x.md5", text),
            ["folder/a.txt:MD5", "/C:/b.txt:MD5", "c\\d\ne:MD5"]
        );
        // A list from a Windows system, and a name on a drive that is no valid text.
        let (text, ..) = encoding_rs::BIG5.encode("中文檔案名稱的測試.txt 00000000");
        let read = read_list("x.sfv", &text);
        assert_eq!(read.claims[0].files[0], "中文檔案名稱的測試.txt");
        let bytes = names::encode(&read.claims[0].files[1]);
        assert_eq!(bytes, text[..text.len() - 9]);
        let (text, ..) = encoding_rs::BIG5.encode("中文檔案名稱的測試.txt");
        assert_eq!(bytes, text[..]);
    }

    #[test]
    fn written_lists_are_read_again() {
        for kind in Kind::ALL {
            let value = hash(kind, b"abc");
            let mut files = vec!["a.txt", "folder/b  c", ";d", "../中文", " e", "f 00000000"];
            if kind != Kind::Crc32 {
                files.extend(["back\\slash", "new\nline"]);
            }
            let sums: Vec<_> = files
                .iter()
                .map(|file| (file.to_string(), value.clone()))
                .collect();
            let text = write_list(kind, &sums).unwrap();
            let list = read_list(&format!("x.{}", kind.ending()), &text);
            assert_eq!(list.unclear, [0; 0]);
            for (claim, file) in list.claims.iter().zip(&files) {
                assert_eq!(claim.files[0].trim_start_matches("./"), *file, "{kind:?}");
                assert_eq!((&claim.kinds[..], &claim.value), (&[kind][..], &value));
            }
            assert_eq!(list.claims.len(), files.len());
        }
        let sums = [("a\nb".to_owned(), "00000000".to_owned())];
        let error = write_list(Kind::Crc32, &sums).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidName);
        assert_eq!(
            write_list(Kind::Md5, &[("a".into(), MD5.into())]).unwrap(),
            { format!("{MD5}  a\n").into_bytes() }
        );
    }

    #[test]
    fn names_of_lists_are_recognised() {
        for name in [
            "a.MD5",
            "b.iso.sha256",
            "SHA256SUMS",
            "md5sums.txt",
            "x.sfv",
            "CHECKSUM",
            "a.b3",
        ] {
            assert!(is_list(name), "{name}");
        }
        for name in ["a.txt", "md5", "sums.zip", "b3"] {
            assert!(!is_list(name), "{name}");
        }
    }

    #[test]
    fn the_way_to_a_file_is_found() {
        let way = |folder: &str, file: &str| relative(&VPath::new(folder), &VPath::new(file));
        assert_eq!(way("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(way("/", "/a"), "a");
        assert_eq!(way("/a/b", "/a/c/d"), "../c/d");
    }
}
