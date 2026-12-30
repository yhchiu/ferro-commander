//! The texts of the user interface.
//!
//! Every text stands next to its translation, so a missing one does not
//! compile. `{0}`, `{1}` stand for what [`fill`] inserts.

use ferro_plugin::Text;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, fmt::Display};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Language {
    /// The language of the operating system, or else English.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-TW")]
    TraditionalChinese,
}

macro_rules! texts {
    ($($name:ident: $english:literal, $chinese:literal;)*) => {
        pub struct Texts {
            /// As plugins expect it.
            pub code: &'static str,
            $(pub $name: &'static str,)*
        }

        static ENGLISH: Texts = Texts { code: "en", $($name: $english,)* };
        static CHINESE: Texts = Texts { code: "zh-TW", $($name: $chinese,)* };

        #[cfg(test)]
        static PAIRS: &[(&str, &str, &str)] = &[$((stringify!($name), $english, $chinese),)*];
    };
}

include!("texts.rs");

thread_local! {
    // The interface lives on one thread. Tests use one thread each.
    static CURRENT: Cell<&'static Texts> = const { Cell::new(&ENGLISH) };
}

pub fn t() -> &'static Texts {
    CURRENT.get()
}

/// A text in every language, for other threads. They do not know which one is in use.
pub fn everywhere(text: impl Fn(&Texts) -> String) -> Text {
    Text::new(&text(&ENGLISH)).with(CHINESE.code, &text(&CHINESE))
}

pub fn set_language(language: Language) {
    let chinese = match language {
        Language::Auto => sys_locale::get_locale().is_some_and(|locale| is_chinese(&locale)),
        Language::English => false,
        Language::TraditionalChinese => true,
    };
    CURRENT.set(if chinese { &CHINESE } else { &ENGLISH });
}

/// The language to expect in names and texts, as the system calls it. Whoever
/// reads the program in English may still have files from elsewhere.
pub fn locale(language: Language) -> String {
    match language {
        Language::TraditionalChinese => CHINESE.code.to_owned(),
        Language::Auto | Language::English => sys_locale::get_locale().unwrap_or_default(),
    }
}

/// Readers of simplified Chinese are better served with this than with English.
fn is_chinese(locale: &str) -> bool {
    locale.split(['-', '_']).next() == Some("zh")
}

/// Puts values in the place of `{0}`, `{1}` and so on.
pub fn fill(text: &str, values: &[&dyn Display]) -> String {
    let mut result = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let end = start + 2;
        let index = rest[start + 1..].bytes().next().unwrap_or(0);
        let value = values.get(usize::from(index.wrapping_sub(b'0')));
        match value {
            Some(value) if rest[end..].starts_with('}') => {
                result.push_str(&value.to_string());
                rest = &rest[end + 1..];
            }
            _ => {
                result.push('{');
                rest = &rest[start + 1..];
            }
        }
    }
    result + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_inserted() {
        assert_eq!(fill("{0} of {1}", &[&1, &"two"]), "1 of two");
        assert_eq!(fill("{1}/{0}", &[&"{1}", &2]), "2/{1}");
        assert_eq!(fill("a { b {9} {", &[&1]), "a { b {9} {");
    }

    #[test]
    fn translations_use_the_same_values() {
        let values = |text: &str| {
            let mut found: Vec<_> = (0..5)
                .filter(|index| text.contains(&format!("{{{index}}}")))
                .collect();
            found.dedup();
            found
        };
        for (name, english, chinese) in PAIRS {
            assert_eq!(values(english), values(chinese), "{name}");
            assert!(!english.is_empty() && !chinese.is_empty(), "{name}");
        }
    }

    #[test]
    fn locales_are_understood() {
        assert!(is_chinese("zh-TW") && is_chinese("zh_HK.UTF-8") && is_chinese("zh"));
        assert!(!is_chinese("en-US") && !is_chinese("C") && !is_chinese("zha"));
    }
}
