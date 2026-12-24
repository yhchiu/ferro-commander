//! Lists of files in the form in which programs on Linux give them to each other.

use std::{
    ffi::OsString,
    fmt::Write,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};

pub const FORMAT: &str = "text/uri-list";

pub fn write(files: &[PathBuf]) -> String {
    let mut list = String::new();
    for file in files {
        list += "file://";
        for byte in file.as_os_str().as_bytes() {
            match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                    list.push(char::from(*byte));
                }
                byte => {
                    let _ = write!(list, "%{byte:02X}");
                }
            }
        }
        list += "\r\n";
    }
    list
}

/// Leaves out what is not a file of this computer.
pub fn read(list: &[u8]) -> Vec<PathBuf> {
    let lines = list.split(|byte| matches!(byte, b'\n' | b'\r' | 0));
    let file = |line: &[u8]| {
        let rest = line.strip_prefix(b"file:")?;
        // There can be the name of a computer, which is nearly always this one.
        let path = match rest.strip_prefix(b"//") {
            Some(rest) => &rest[rest.iter().position(|byte| *byte == b'/')?..],
            None => rest,
        };
        path.starts_with(b"/")
            .then(|| OsString::from_vec(decode(path)).into())
    };
    lines.filter_map(file).collect()
}

fn decode(text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((first, more)) = rest.split_first() {
        let code = more.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &more[2..];
            }
            None => {
                bytes.push(*first);
                rest = more;
            }
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_names_survive() {
        let broken = OsString::from_vec(b"/tmp/\xff\n".to_vec());
        let files = ["/tmp/a b/100% ü#?.txt", "/文件"].map(PathBuf::from);
        let files = [&files[..], &[broken.into()]].concat();
        let list = write(&files);
        assert!(list.starts_with("file:///tmp/a%20b/100%25%20%C3%BC%23%3F.txt\r\n"));
        assert_eq!(read(list.as_bytes()), files);
    }

    #[test]
    fn lists_of_others_are_understood() {
        let list = b"# a remark\r\nfile:///a%2fb\nfile:/short\r\nfile://computer/c\n\
            https://example.org/d\nfile://\nfile:///100%\nfile:///%zz\0";
        let expected = ["/a/b", "/short", "/c", "/100%", "/%zz"].map(PathBuf::from);
        assert_eq!(read(list), expected);
        assert!(read(b"").is_empty());
    }
}
