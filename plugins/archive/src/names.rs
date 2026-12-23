//! How names in archives are encoded. Old programs used whatever was common on the
//! computer, and did not write down what that was.

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, SHIFT_JIS};
use ferro_plugin::vfs::names;

/// The upper half of the characters that MS-DOS had in America and Western Europe.
const DOS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// How to read names that are not in UTF-8.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Names {
    Dos,
    Known(&'static Encoding),
}

impl Names {
    /// Uses what the user has chosen, or else finds out from all names together.
    /// `language` is the one of the user, and `is_dos` whether a program for MS-DOS or
    /// Windows made the archive.
    pub fn new<'a>(
        chosen: &str,
        names: impl Iterator<Item = &'a [u8]>,
        language: &str,
        is_dos: bool,
    ) -> Self {
        if chosen == "cp437" {
            return Self::Dos;
        }
        if let Some(encoding) = Encoding::for_label(chosen.as_bytes()) {
            return Self::Known(encoding);
        }
        let old: Vec<_> = names
            .filter(|name| std::str::from_utf8(name).is_err())
            .collect();
        guess(&old, language, is_dos)
    }

    pub fn decode(self, name: &[u8]) -> String {
        if let Ok(text) = std::str::from_utf8(name) {
            return text.to_owned();
        }
        match self {
            Self::Dos => {
                let text = name.iter().map(|&byte| match byte.checked_sub(128) {
                    None => char::from(byte),
                    Some(upper) => DOS.chars().nth(upper.into()).unwrap_or('?'),
                });
                text.collect()
            }
            Self::Known(encoding) => {
                match encoding.decode_without_bom_handling_and_without_replacement(name) {
                    Some(text) => text.into_owned(),
                    // At least it can be told apart from others.
                    None => names::decode(name),
                }
            }
        }
    }
}

fn guess(old: &[&[u8]], language: &str, is_dos: bool) -> Names {
    // Where people speak this language says more than a few short names.
    let country: Option<&[u8]> = match language {
        "zh-TW" | "zh-HK" => Some(b"tw"),
        "zh" | "zh-CN" => Some(b"cn"),
        "ja" => Some(b"jp"),
        "ko" => Some(b"kr"),
        _ => None,
    };
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    for name in old {
        detector.feed(name, false);
        detector.feed(b"\n", false);
    }
    detector.feed(b"", true);
    let usual = detector.guess(country, Utf8Detection::Deny);
    let other = detector.guess(None, Utf8Detection::Deny);
    // An archive may come from another country, though. Then the names consist of
    // characters that nobody uses.
    let guess = if odd_characters(old, other) + 20 < odd_characters(old, usual) {
        other
    } else {
        usual
    };
    let is_western = guess.is_single_byte();
    if is_western && is_dos {
        Names::Dos
    } else {
        Names::Known(guess)
    }
}

/// How many percent of the characters are rare ones. The common characters of East Asian
/// languages have codes of their own range.
fn odd_characters(names: &[&[u8]], encoding: &'static Encoding) -> usize {
    let common = if encoding == BIG5 {
        0xA1..=0xC6
    } else if encoding == GBK || encoding == GB18030 {
        0xA1..=0xD7
    } else if encoding == SHIFT_JIS {
        0x81..=0x97
    } else if encoding == EUC_JP {
        0xA1..=0xCF
    } else if encoding == EUC_KR {
        0xA1..=0xC8
    } else {
        return 0;
    };
    let (mut all, mut odd, mut low) = (0, 0, 0);
    for name in names {
        let mut bytes = name.iter();
        while let Some(byte) = bytes.next() {
            if *byte >= 0x80 {
                all += 1;
                odd += usize::from(!common.contains(byte));
                // These are one character each in Japanese.
                if encoding != SHIFT_JIS || !(0xA0..0xE0).contains(byte) {
                    low += usize::from(bytes.next().is_some_and(|&second| second < 0x80));
                }
            }
        }
    }
    if encoding == BIG5 && all >= 8 && low == 0 {
        // The second byte of every third character should have been below 0x80. In other
        // encodings it never is.
        return 100;
    }
    odd * 100 / all.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::WINDOWS_1252;

    fn guessed(names: &[&str], encoding: &'static Encoding, language: &str) -> Vec<String> {
        let old: Vec<_> = names.iter().map(|name| encoding.encode(name).0).collect();
        let found = Names::new("", old.iter().map(|name| &**name), language, true);
        old.iter().map(|name| found.decode(name)).collect()
    }

    #[test]
    fn old_names_are_recognised() {
        // The second byte of some of these characters is a backslash.
        let taiwan = ["新增資料夾/許功蓋.txt", "報告書(最終版).doc", "照片"];
        let china = ["新建文件夹/简体中文.txt", "报告(最终版).doc", "说明书.pdf"];
        let japan = ["新しいフォルダ/表示ソフト.txt", "ﾃｽﾄ結果.xls", "予定表"];
        let korea = ["새 폴더/한국어 문서.txt", "사진 모음.jpg"];
        for language in ["zh-TW", "en"] {
            assert_eq!(guessed(&taiwan, BIG5, language), taiwan, "{language}");
            assert_eq!(guessed(&china, GBK, language), china, "{language}");
            assert_eq!(guessed(&japan, SHIFT_JIS, language), japan, "{language}");
            assert_eq!(guessed(&korea, EUC_KR, language), korea, "{language}");
        }
        // A single short name says little, except together with the language.
        assert_eq!(guessed(&["許功蓋.txt"], BIG5, "zh-TW"), ["許功蓋.txt"]);
    }

    #[test]
    fn western_names_depend_on_the_system() {
        let dos = [&b"Stra\xE1e/\x94l.txt"[..]];
        let names = Names::new("", dos.iter().copied(), "en", true);
        assert_eq!(names.decode(dos[0]), "Straße/öl.txt");
        let windows = [&b"Stra\xDFe/\xF6l.txt"[..], b"r\xE9sum\xE9.txt"];
        let names = Names::new("", windows.iter().copied(), "en", false);
        assert_eq!(names, Names::Known(WINDOWS_1252));
        assert_eq!(names.decode(windows[1]), "résumé.txt");
        assert_eq!(DOS.chars().count(), 128);
    }

    #[test]
    fn the_user_knows_best() {
        let name = BIG5.encode("許功蓋").0;
        let choose = |encoding| Names::new(encoding, [&*name].into_iter(), "en", true);
        assert_eq!(choose("big5").decode(&name), "許功蓋");
        assert_ne!(choose("gbk").decode(&name), "許功蓋");
        assert_eq!(choose("cp437"), Names::Dos);
        // UTF-8 is what it is, and what is not understood stays distinguishable.
        assert_eq!(choose("big5").decode("許功蓋".as_bytes()), "許功蓋");
        let odd = choose("utf-8").decode(b"a\xFF");
        assert_eq!(names::encode(&odd), b"a\xFF");
    }
}
