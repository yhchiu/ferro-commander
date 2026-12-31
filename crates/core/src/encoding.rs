//! Finding out how texts are encoded.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

/// Whether the start of a file looks like something else than text.
pub fn is_binary(data: &[u8]) -> bool {
    let start = &data[..data.len().min(8192)];
    start.contains(&0) && detect(start).0 != UTF_16LE && detect(start).0 != UTF_16BE
}

/// Finds out the encoding of a text, and the length of its byte order mark.
pub fn detect(data: &[u8]) -> (&'static Encoding, usize) {
    if let Some((encoding, length)) = Encoding::for_bom(data) {
        return (encoding, length);
    }
    let start = &data[..data.len().min(1 << 16)];
    if let Some(encoding) = utf_16_without_mark(start) {
        return (encoding, 0);
    }
    let is_utf_8 = match std::str::from_utf8(start) {
        Ok(_) => true,
        // The cut may have gone through a character. Whoever has read only the start of a
        // file does not tell, but then there are others before it.
        Err(error) => {
            let is_cut = start.len() < data.len() || !start[..error.valid_up_to()].is_ascii();
            error.error_len().is_none() && is_cut
        }
    };
    if is_utf_8 {
        return (UTF_8, 0);
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(start, start.len() == data.len());
    (detector.guess(None, chardetng::Utf8Detection::Allow), 0)
}

/// Western text in UTF-16 has a zero in every other byte.
fn utf_16_without_mark(data: &[u8]) -> Option<&'static Encoding> {
    let zeros = |offset: usize| {
        data.iter()
            .skip(offset)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count()
    };
    let (even, odd, pairs) = (zeros(0), zeros(1), data.len() / 2);
    if pairs < 2 {
        None
    } else if odd * 10 > pairs * 4 && even * 20 < pairs {
        Some(UTF_16LE)
    } else if even * 10 > pairs * 4 && odd * 20 < pairs {
        Some(UTF_16BE)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::BIG5;

    #[test]
    fn encodings_are_recognised() {
        assert_eq!(detect(b"plain").0, UTF_8);
        assert_eq!(detect("中文".as_bytes()).0, UTF_8);
        assert_eq!(detect(b"\xef\xbb\xbfx"), (UTF_8, 3));
        assert_eq!(detect(b"\xff\xfex\0"), (UTF_16LE, 2));
        assert_eq!(detect(b"\0H\0e\0l\0l\0o").0, UTF_16BE);
        assert_eq!(detect(b"H\0e\0l\0l\0o\0").0, UTF_16LE);
        let sentence = "這是一份以大五碼儲存的繁體中文文件，用來測試編碼偵測。";
        let (data, ..) = BIG5.encode(sentence);
        assert_eq!(detect(&data).0, BIG5);
        assert!(is_binary(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0>\0"));
        assert!(!is_binary(b"H\0e\0l\0l\0o\0") && !is_binary(b""));
    }

    #[test]
    fn a_cut_character_is_no_other_encoding() {
        let text = "中".repeat(30_000);
        assert_eq!(detect(text.as_bytes()).0, UTF_8);
        // Whoever reads only the start of a file has cut it already.
        for length in [100, 1 << 16] {
            assert_eq!(detect(&text.as_bytes()[..length]).0, UTF_8);
        }
        assert_ne!(detect(b"caf\xe9").0, UTF_8);
    }
}
