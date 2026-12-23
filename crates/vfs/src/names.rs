//! Reversible conversion between operating-system file names and strings.
//!
//! A byte that is not part of valid UTF-8 becomes a private-use character:
//! byte `0xNN` maps to `U+F7NN`. Only bytes `0x80..=0xFF` can be invalid, so
//! the range is `U+F780..=U+F7FF`. A genuine character from that range is
//! escaped byte by byte as well, so no two names ever map to the same string.

use std::borrow::Cow;

const FIRST: u32 = 0xF780;
const LAST: u32 = 0xF7FF;

fn is_escape(c: char) -> bool {
    (FIRST..=LAST).contains(&(c as u32))
}

fn escape(byte: u8) -> char {
    debug_assert!(byte >= 0x80);
    char::from_u32(0xF700 + u32::from(byte)).expect("private-use characters are valid")
}

/// Turns raw bytes into a string that [`encode`] turns back.
pub fn decode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if is_escape(c) {
                let mut buffer = [0; 4];
                out.extend(c.encode_utf8(&mut buffer).bytes().map(escape));
            } else {
                out.push(c);
            }
        }
        out.extend(chunk.invalid().iter().copied().map(escape));
    }
    out
}

/// The inverse of [`decode`].
pub fn encode(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    for c in name.chars() {
        if is_escape(c) {
            out.push((c as u32 - 0xF700) as u8);
        } else {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
    out
}

/// The name of the first file if this one is a later part of the same archive, such as
/// `a.part1.rar` for `a.part2.rar`.
pub fn first_part(name: &str) -> Option<String> {
    let (stem, ending) = name.rsplit_once('.')?;
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if ending.eq_ignore_ascii_case("rar") {
        let (stem, part) = stem.rsplit_once('.')?;
        let (word, number) = part.split_at_checked(4)?;
        let is_part = word.eq_ignore_ascii_case("part") && is_number(number);
        let first = format!("{:0width$}", 1, width = number.len());
        return (is_part && number.parse::<u32>() != Ok(1))
            .then(|| format!("{stem}.{word}{first}.{ending}"));
    }
    if is_number(ending) && ending.len() == 3 {
        return (ending != "001").then(|| format!("{stem}.001"));
    }
    // `.r00` comes after `.rar`, and `.s00` after `.r99`. In zip archives, the file with
    // the usual name is the last one, but the one to begin with nevertheless.
    let (letter, number) = ending.split_at_checked(1)?;
    let first = match letter.as_bytes() {
        _ if number.len() != 2 || !is_number(number) => return None,
        b"r" | b"s" => "rar",
        b"R" | b"S" => "RAR",
        b"z" => "zip",
        b"Z" => "ZIP",
        _ => return None,
    };
    Some(format!("{stem}.{first}"))
}

/// The name as shown to the user, with undecodable bytes replaced by U+FFFD.
pub fn display(name: &str) -> Cow<'_, str> {
    if name.chars().any(is_escape) {
        Cow::Owned(
            name.chars()
                .map(|c| if is_escape(c) { '\u{FFFD}' } else { c })
                .collect(),
        )
    } else {
        Cow::Borrowed(name)
    }
}

#[cfg(unix)]
pub(crate) fn from_os(name: &std::ffi::OsStr) -> String {
    use std::os::unix::ffi::OsStrExt;
    decode(name.as_bytes())
}

#[cfg(unix)]
pub(crate) fn to_os(name: &str) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(encode(name))
}

/// Windows names are UTF-16 in which surrogates may be unpaired. Those are
/// carried as the three bytes a surrogate would have in UTF-8, which are not
/// valid UTF-8 and therefore get escaped.
#[cfg(any(windows, test))]
fn from_wide(wide: impl Iterator<Item = u16>) -> String {
    let mut bytes = Vec::new();
    for unit in char::decode_utf16(wide) {
        match unit {
            Ok(c) => bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
            Err(error) => {
                let unit = error.unpaired_surrogate();
                bytes.push(0xE0 | (unit >> 12) as u8);
                bytes.push(0x80 | ((unit >> 6) & 0x3F) as u8);
                bytes.push(0x80 | (unit & 0x3F) as u8);
            }
        }
    }
    decode(&bytes)
}

#[cfg(any(windows, test))]
fn to_wide(name: &str) -> Vec<u16> {
    let bytes = encode(name);
    let mut out = Vec::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.extend(chunk.valid().encode_utf16());
        // A surrogate's three bytes are reported as separate invalid chunks, so
        // reassemble them from the last units written.
        for &byte in chunk.invalid() {
            out.push(0xDC00 | u16::from(byte));
        }
    }
    join_surrogates(out)
}

/// Folds each run of three byte markers that spells a surrogate back into it.
#[cfg(any(windows, test))]
fn join_surrogates(units: Vec<u16>) -> Vec<u16> {
    let byte = |unit: u16| (0xDC80..=0xDCFF).contains(&unit).then_some(unit & 0xFF);
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let previous_is_high = out.last().is_some_and(|u| (0xD800..0xDC00).contains(u));
        let window = [units.get(i), units.get(i + 1), units.get(i + 2)].map(|u| u.copied());
        if let [Some(a), Some(b), Some(c)] = window
            && !previous_is_high
            && let (Some(a), Some(b), Some(c)) = (byte(a), byte(b), byte(c))
            && a == 0xED
        {
            out.push(((a & 0x0F) << 12) | ((b & 0x3F) << 6) | (c & 0x3F));
            i += 3;
        } else {
            out.push(units[i]);
            i += 1;
        }
    }
    out
}

#[cfg(windows)]
pub(crate) fn from_os(name: &std::ffi::OsStr) -> String {
    use std::os::windows::ffi::OsStrExt;
    from_wide(name.encode_wide())
}

#[cfg(windows)]
pub(crate) fn to_os(name: &str) -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(&to_wide(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_parts_lead_to_the_first() {
        let check = |name: &str, first: &str| {
            let found = first_part(name).unwrap_or_default();
            assert_eq!(found, first, "{name}");
        };
        check("a.part2.rar", "a.part1.rar");
        check("a.b.Part017.RAR", "a.b.Part001.RAR");
        check("a.r00", "a.rar");
        check("a.S17", "a.RAR");
        check("a.z01", "a.zip");
        check("a.7z.002", "a.7z.001");
        for first in ["a.part1.rar", "a.part01.rar", "a.rar", "a.7z.001", "a.zip"] {
            check(first, "");
        }
        for other in [
            "",
            "a",
            "a.party.rar",
            "a.part.rar",
            "a.r1",
            "a.é1",
            "a.1234",
            "part2.rar",
        ] {
            check(other, "");
        }
    }

    #[test]
    fn ordinary_names_are_unchanged() {
        for name in ["readme.md", "報告 最終版.docx", "🦀.rs"] {
            assert_eq!(decode(name.as_bytes()), name);
            assert_eq!(encode(name), name.as_bytes());
        }
    }

    #[test]
    fn every_byte_sequence_round_trips() {
        // "中文" in Big5, a lone continuation byte, a truncated sequence, and
        // genuine characters from the escape range.
        let cases: [&[u8]; 5] = [
            b"\xA4\xA4\xA4\xE5.txt",
            b"a\x80b",
            b"\xE4\xB8",
            "\u{F780}\u{F7FF}".as_bytes(),
            b"\xFF",
        ];
        for case in cases {
            assert_eq!(encode(&decode(case)), case, "{case:x?}");
        }
        for a in 0..=255u8 {
            for b in [0x20, 0x80, 0xBF, 0xC3, 0xEF, 0xFF] {
                let bytes = [a, b, a];
                assert_eq!(encode(&decode(&bytes)), bytes);
            }
        }
    }

    #[test]
    fn different_names_never_collide() {
        assert_ne!(decode(b"\x80"), decode("\u{F780}".as_bytes()));
    }

    #[test]
    fn undecodable_bytes_are_shown_as_replacement_characters() {
        assert_eq!(display(&decode(b"a\xFFb")), "a\u{FFFD}b");
        assert_eq!(display("plain"), "plain");
    }

    #[test]
    fn wide_names_round_trip() {
        let cases: [&[u16]; 6] = [
            &[0x41, 0x4E2D],
            &[0xD83E, 0xDD80],
            &[0xD800],
            &[0xDC00, 0x41],
            &[0x41, 0xDFFF, 0xD800],
            &[0xF780],
        ];
        for case in cases {
            assert_eq!(to_wide(&from_wide(case.iter().copied())), case, "{case:x?}");
        }
    }
}
