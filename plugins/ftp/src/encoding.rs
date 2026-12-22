use encoding_rs::Encoding;
use ferro_plugin::{
    Text,
    vfs::{Result, VfsError, names},
};
use std::io;

/// How a server writes file names. FTP itself has no say in it, and servers from
/// before UTF-8 use whatever their operating system did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameEncoding {
    Utf8,
    Big5,
    Gb18030,
    ShiftJis,
    EucKr,
    Windows1252,
}

impl NameEncoding {
    pub const ALL: [Self; 6] = [
        Self::Utf8,
        Self::Big5,
        Self::Gb18030,
        Self::ShiftJis,
        Self::EucKr,
        Self::Windows1252,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Big5 => "big5",
            Self::Gb18030 => "gb18030",
            Self::ShiftJis => "shift_jis",
            Self::EucKr => "euc-kr",
            Self::Windows1252 => "windows-1252",
        }
    }

    pub fn title(self) -> Text {
        let (english, chinese) = match self {
            Self::Utf8 => ("UTF-8", "UTF-8"),
            Self::Big5 => ("Traditional Chinese (Big5)", "繁體中文（Big5）"),
            Self::Gb18030 => ("Simplified Chinese (GB18030)", "簡體中文（GB18030）"),
            Self::ShiftJis => ("Japanese (Shift JIS)", "日文（Shift JIS）"),
            Self::EucKr => ("Korean (EUC-KR)", "韓文（EUC-KR）"),
            Self::Windows1252 => ("Western (Windows-1252)", "西歐（Windows-1252）"),
        };
        Text::new(english).with("zh-TW", chinese)
    }

    pub fn from_id(id: &str) -> Result<Self> {
        if id.is_empty() {
            return Ok(Self::Utf8);
        }
        Self::ALL
            .into_iter()
            .find(|encoding| encoding.id() == id)
            .ok_or_else(|| VfsError::other(format!("unknown encoding {id:?}")))
    }

    fn table(self) -> Option<&'static Encoding> {
        match self {
            Self::Utf8 => None,
            Self::Big5 => Some(encoding_rs::BIG5),
            Self::Gb18030 => Some(encoding_rs::GB18030),
            Self::ShiftJis => Some(encoding_rs::SHIFT_JIS),
            Self::EucKr => Some(encoding_rs::EUC_KR),
            Self::Windows1252 => Some(encoding_rs::WINDOWS_1252),
        }
    }
}

impl suppaftp::Encoding for NameEncoding {
    fn decode(&self, bytes: &[u8]) -> String {
        match self
            .table()
            .and_then(|table| table.decode_without_bom_handling_and_without_replacement(bytes))
        {
            Some(text) => text.into_owned(),
            // UTF-8, or bytes that do not fit the chosen encoding. Undecodable
            // names look odd this way, but can still be opened and renamed.
            None => names::decode(bytes),
        }
    }

    fn encode(&self, text: &str) -> io::Result<Vec<u8>> {
        let raw = names::encode(text);
        let is_escaped = raw != text.as_bytes();
        match self.table() {
            Some(table) if !is_escaped => match table.encode(text) {
                (bytes, _, false) => Ok(bytes.into_owned()),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{text:?} cannot be written in the encoding of the server"),
                )),
            },
            _ => Ok(raw),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use suppaftp::Encoding as _;

    #[test]
    fn big5_names_round_trip() {
        // The second byte of these characters is a backslash or a bar, which
        // naive clients trip over.
        for name in ["中文檔案.txt", "功能許蓋.doc", "RETR /公共/育.zip\r\n"] {
            let bytes = NameEncoding::Big5.encode(name).unwrap();
            assert_ne!(bytes, name.as_bytes());
            assert_eq!(NameEncoding::Big5.decode(&bytes), name);
        }
    }

    #[test]
    fn unrepresentable_names_are_refused() {
        assert!(NameEncoding::Big5.encode("🦀").is_err());
        assert!(NameEncoding::Utf8.encode("🦀").is_ok());
    }

    #[test]
    fn wrong_encoding_still_round_trips() {
        let bytes = b"\xFF\xA4.txt";
        for encoding in NameEncoding::ALL {
            let text = encoding.decode(bytes);
            assert_eq!(encoding.encode(&text).unwrap(), bytes, "{encoding:?}");
        }
    }

    #[test]
    fn ids_are_stable() {
        for encoding in NameEncoding::ALL {
            assert_eq!(NameEncoding::from_id(encoding.id()).unwrap(), encoding);
        }
        assert!(NameEncoding::from_id("klingon").is_err());
    }
}
