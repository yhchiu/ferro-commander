//! Sizes, times and errors as people like to read them.

use crate::i18n::{fill, t};
use ferro_core::Location;
use ferro_plugin::{abi::ABI_VERSION, host::LoadError};
use ferro_vfs::{Caps, Entry, ErrorKind, LocalFs, Shortage, VPath, VfsError};
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use std::{borrow::Cow, path::MAIN_SEPARATOR_STR};

/// Three significant digits and a unit.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // 1023.6 would be shown as 1024.
    while value >= 1023.5 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = match value {
        ..9.995 => 2,
        ..99.95 => 1,
        _ => 0,
    };
    format!("{value:.digits$} {}", UNITS[unit])
}

/// All digits, in groups of three.
pub fn exact(number: u64) -> String {
    let digits = number.to_string();
    let mut result = String::with_capacity(digits.len() * 4 / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

/// Local time of a value in milliseconds.
pub fn time(milliseconds: i64) -> String {
    time_in(milliseconds, &TimeZone::system())
}

fn time_in(milliseconds: i64, zone: &TimeZone) -> String {
    write_time(milliseconds, zone, "%Y-%m-%d %H:%M")
}

fn write_time(milliseconds: i64, zone: &TimeZone, format: &str) -> String {
    match Timestamp::from_millisecond(milliseconds) {
        Ok(time) => time
            .to_zoned_datetime(zone.clone())
            .strftime(format)
            .to_string(),
        Err(_) => String::new(),
    }
}

/// Local time with seconds, which [`parse_time`] understands.
pub fn exact_time(milliseconds: i64) -> String {
    write_time(milliseconds, &TimeZone::system(), "%Y-%m-%d %H:%M:%S")
}

/// The time it is, like [`exact_time`].
pub fn now() -> String {
    exact_time(Timestamp::now().as_millisecond())
}

/// Reads a local time, such as `2026-12-31 23:59`. Everything after the day can be missing.
pub fn parse_time(text: &str) -> Option<i64> {
    parse_time_in(text, &TimeZone::system())
}

fn parse_time_in(text: &str, zone: &TimeZone) -> Option<i64> {
    let text = text.trim().replace('/', "-");
    let time = match text.split_once(' ') {
        None => Date::strptime("%Y-%m-%d", &text).ok()?.at(0, 0, 0, 0),
        Some((date, time)) => {
            let formats = ["%H:%M:%S", "%H:%M"].iter();
            let mut times = formats.filter_map(|format| Time::strptime(format, time.trim()).ok());
            let date = Date::strptime("%Y-%m-%d", date).ok()?;
            date.to_datetime(times.next()?)
        }
    };
    Some(zone.to_timestamp(time).ok()?.as_millisecond())
}

pub fn duration(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A location the way the user would write it.
pub fn location(location: &Location) -> String {
    if let Some(file) = location.file() {
        // An archive is written like a folder.
        let inside = location.path.relative_to(&VPath::root());
        let inside = ferro_vfs::names::display(inside.unwrap_or_default()).into_owned();
        let is_local = location.outermost().fs.caps().has(Caps::LOCAL);
        let mut text = self::location(&file);
        if !inside.is_empty() {
            let separator = if is_local { MAIN_SEPARATOR_STR } else { "/" };
            text += separator;
            text += &inside.replace('/', separator);
        }
        text
    } else if location.fs.caps().has(Caps::LOCAL) {
        LocalFs::show(&location.path)
    } else {
        let path = ferro_vfs::names::display(location.path.as_str()).into_owned();
        location.fs.label() + if path == "/" { "" } else { &path }
    }
}

/// A name without the characters that only the program understands.
pub fn name(entry: &Entry) -> String {
    ferro_vfs::names::display(&entry.name).into_owned()
}

/// Up to so many letters of a text. This is where names say what they are.
pub fn start_of(text: &str, most: usize) -> Cow<'_, str> {
    match text.chars().count() > most {
        true => (text.chars().take(most - 1).collect::<String>() + "…").into(),
        false => text.into(),
    }
}

/// The same from the end, which tells paths apart.
pub fn end_of(text: &str, most: usize) -> Cow<'_, str> {
    match text.chars().count().checked_sub(most) {
        Some(more @ 1..) => {
            let rest: String = text.chars().skip(more + 1).collect();
            format!("…{rest}").into()
        }
        _ => text.into(),
    }
}

/// Why a plugin cannot be used.
pub fn load_error(reason: &LoadError) -> String {
    let t = t();
    match reason {
        LoadError::Unreadable(failure) => error(failure),
        LoadError::NotALibrary => t.load_no_library.to_owned(),
        LoadError::Incomplete => t.load_incomplete.to_owned(),
        LoadError::Foreign(target) => fill(t.load_foreign, &[target]),
        LoadError::NotAPlugin => t.load_no_plugin.to_owned(),
        LoadError::OtherVersion(Some(version)) => {
            let text = if *version > ABI_VERSION {
                t.load_newer
            } else {
                t.load_older
            };
            fill(text, &[version, &ABI_VERSION])
        }
        LoadError::OtherVersion(None) => t.load_other_version.to_owned(),
        LoadError::Failed(message) => fill(t.load_failed, &[message]),
    }
}

/// What went wrong in the language of the user, plus the words of the system if
/// they say more.
pub fn error(error: &VfsError) -> String {
    let t = t();
    if let Some(shortage) = &error.shortage {
        return self::shortage(shortage);
    }
    if let Some(bytes) = error.bytes_to_copy() {
        return fill(t.err_copy_first, &[&size(bytes)]);
    }
    let text = match error.kind {
        ErrorKind::NotFound => t.err_not_found,
        ErrorKind::PermissionDenied
            if error.detail.as_deref() == Some(VfsError::NO_RIGHT_TO_LINK) =>
        {
            t.err_no_right_to_link
        }
        ErrorKind::PermissionDenied => t.err_denied,
        ErrorKind::AlreadyExists => t.err_exists,
        ErrorKind::NotEmpty => t.err_not_empty,
        ErrorKind::NotADirectory => t.err_not_folder,
        ErrorKind::IsADirectory => t.err_is_folder,
        ErrorKind::NoSpace => t.err_no_space,
        ErrorKind::ReadOnly => t.err_read_only,
        ErrorKind::InUse => t.err_in_use,
        ErrorKind::InvalidName => t.err_name,
        ErrorKind::Unsupported | ErrorKind::CrossDevice => t.err_unsupported,
        ErrorKind::AuthFailed => t.err_auth,
        ErrorKind::UntrustedCertificate => t.err_certificate,
        ErrorKind::ConnectionFailed => t.err_connection,
        ErrorKind::Timeout => t.err_timeout,
        ErrorKind::Cancelled => t.err_cancelled,
        // Who compares copies has nothing to add.
        ErrorKind::Damaged if error.message.is_empty() => t.err_damaged,
        ErrorKind::Damaged => t.err_broken,
        ErrorKind::Other if error.detail.as_deref() == Some(VfsError::ONLINE_ONLY) => {
            return t.err_online_only.to_owned();
        }
        ErrorKind::Other if error.detail.as_deref() == Some(VfsError::TOO_LARGE) => t.err_too_large,
        ErrorKind::Other if error.message.is_empty() => t.err_other,
        ErrorKind::Other => return error.message.clone(),
    };
    // The system only repeats what these say.
    let is_clear = matches!(
        error.kind,
        ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::AlreadyExists
    );
    if error.message.is_empty() || is_clear {
        text.to_owned()
    } else {
        format!("{text}\n{}", error.message)
    }
}

/// Which place is full, and what would help.
pub fn shortage(shortage: &Shortage) -> String {
    let t = t();
    let place = match (shortage.is_temporary, shortage.is_server) {
        (true, _) => t.err_no_temporary_space,
        (false, true) => t.err_no_space_on,
        (false, false) => t.err_no_space_in,
    };
    let mut lines = vec![fill(place, &[&shortage.place])];
    let mut numbers = Vec::new();
    if let Some(needed) = shortage.needed {
        let text = match shortage.is_most {
            true => t.err_needed_most,
            false => t.err_needed,
        };
        numbers.push(fill(text, &[&size(needed)]));
    }
    if let Some(limit) = shortage.limit {
        numbers.push(fill(t.err_temporary_limit, &[&size(limit)]));
    } else if let (Some(free), Some(kept)) = (shortage.free, shortage.kept) {
        numbers.push(fill(t.err_free, &[&size(free), &size(kept)]));
    } else if let Some(free) = shortage.free {
        numbers.push(fill(t.err_free_there, &[&size(free)]));
    }
    if !numbers.is_empty() {
        lines.push(numbers.join(" "));
    }
    lines.join("\n")
}

/// Why whoever goes back in an archive has to wait.
pub fn slow(shortage: &Shortage) -> String {
    let t = t();
    match (shortage.limit, shortage.needed) {
        (Some(limit), _) => fill(t.slow_limit, &[&size(limit)]),
        (None, Some(needed)) => fill(t.slow_no_room, &[&size(needed), &shortage.place]),
        (None, None) => fill(t.slow_little_room, &[&shortage.place]),
    }
}

/// A size as the user writes it, such as `10 MB`, `1.5g` or `300`.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim().to_ascii_lowercase();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let power = match unit.trim() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 1,
        "m" | "mb" | "mib" => 2,
        "g" | "gb" | "gib" => 3,
        "t" | "tb" | "tib" => 4,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    Some((number * 1024_f64.powi(power)) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_right_is_explained() {
        let mut denied = VfsError::from(ErrorKind::PermissionDenied);
        assert_eq!(error(&denied), t().err_denied);
        denied.detail = Some(VfsError::NO_RIGHT_TO_LINK.to_owned());
        assert_eq!(error(&denied), t().err_no_right_to_link);
    }

    #[test]
    fn full_places_have_a_name() {
        use crate::i18n::{Language, set_language};
        let shortage = |is_temporary, is_server, needed, free, kept| Shortage {
            place: "/a/b".into(),
            is_temporary,
            is_server,
            needed,
            free,
            kept,
            ..Shortage::default()
        };
        let (five, one, half) = (Some(5 << 30), Some(1 << 30), Some(512 << 20));
        let most = Shortage {
            is_most: true,
            ..shortage(false, true, five, one, None)
        };
        let limited = Shortage {
            limit: one,
            ..shortage(true, false, five, one, half)
        };
        let cases = [
            (
                shortage(false, false, five, one, None),
                "There is not enough room in /a/b\n5.00 GB are needed. 1.00 GB are free.",
                "/a/b 的空間不足\n需要 5.00 GB。 可用 1.00 GB。",
            ),
            (
                shortage(false, false, None, None, None),
                "There is not enough room in /a/b",
                "/a/b 的空間不足",
            ),
            (
                most,
                "There is not enough room on the server, in /a/b\n\
                 Up to 5.00 GB are needed. 1.00 GB are free.",
                "伺服器的空間不足，位置在 /a/b\n最多需要 5.00 GB。 可用 1.00 GB。",
            ),
            (
                shortage(false, true, None, None, None),
                "There is not enough room on the server, in /a/b",
                "伺服器的空間不足，位置在 /a/b",
            ),
            (
                shortage(true, false, five, one, half),
                "There is not enough room for temporary files in /a/b\n\
                 5.00 GB are needed. 1.00 GB are free, and 512 MB of that stay free.",
                "暫存檔的空間不足，位置在 /a/b\n\
                 需要 5.00 GB。 可用 1.00 GB，其中 512 MB 會保留不用。",
            ),
            (
                shortage(true, false, None, None, None),
                "There is not enough room for temporary files in /a/b",
                "暫存檔的空間不足，位置在 /a/b",
            ),
            (
                limited,
                "There is not enough room for temporary files in /a/b\n\
                 5.00 GB are needed. Temporary files may not take more than 1.00 GB.",
                "暫存檔的空間不足，位置在 /a/b\n\
                 需要 5.00 GB。 暫存檔最多只能使用 1.00 GB。",
            ),
        ];
        for (shortage, english, chinese) in cases {
            let full = VfsError::from(ErrorKind::NoSpace).with_shortage(shortage);
            set_language(Language::English);
            assert_eq!(error(&full), english);
            set_language(Language::TraditionalChinese);
            assert_eq!(error(&full), chinese);
        }
        // This has nothing to do with the room.
        let large = VfsError::too_large("413");
        assert!(error(&large).starts_with("檔案太大"));
        set_language(Language::English);
        assert!(error(&large).starts_with("The file is too large"));
        let large = std::io::Error::from(std::io::ErrorKind::FileTooLarge);
        assert!(error(&large.into()).starts_with("The file is too large"));
    }

    #[test]
    fn long_texts_are_cut_between_letters() {
        assert_eq!(start_of("資料夾", 3), "資料夾");
        assert_eq!(start_of("資料夾", 2), "資…");
        assert_eq!(end_of("/a/資料夾", 6), "/a/資料夾");
        assert_eq!(end_of("/a/資料夾", 4), "…資料夾");
        assert_eq!(end_of("", 4), "");
    }

    #[test]
    fn sizes_have_three_digits() {
        let cases = [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.00 KB"),
            (1536, "1.50 KB"),
            (10_240, "10.0 KB"),
            (102_400, "100 KB"),
            (1024 * 1024 - 1, "1.00 MB"),
            (u64::MAX, "16.0 EB"),
        ];
        for (bytes, text) in cases {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn sizes_can_be_typed() {
        let cases = [
            ("300", Some(300)),
            (" 1 KB ", Some(1024)),
            ("1.5m", Some(1_572_864)),
            ("2GiB", Some(2 << 30)),
            ("0", Some(0)),
            ("", None),
            ("MB", None),
            ("1.2.3", None),
            ("-1", None),
            ("5 miles", None),
        ];
        for (text, bytes) in cases {
            assert_eq!(parse_size(text), bytes, "{text}");
        }
    }

    #[test]
    fn numbers_and_times_are_readable() {
        assert_eq!(exact(0), "0");
        assert_eq!(exact(999), "999");
        assert_eq!(exact(1_234_567), "1,234,567");
        assert_eq!(time_in(0, &TimeZone::UTC), "1970-01-01 00:00");
        assert_eq!(time_in(i64::MAX, &TimeZone::UTC), "");
        assert_eq!(duration(59), "0:59");
        assert_eq!(duration(3661), "1:01:01");
    }

    #[test]
    fn times_can_be_typed() {
        let day = 86_400_000;
        for (text, expected) in [
            ("1970-01-02", Some(day)),
            (" 1970-01-02 00:01 ", Some(day + 60_000)),
            ("1970/1/2 1:02:03", Some(day + 3_723_000)),
            ("1969-12-31 23:59:59", Some(-1000)),
            ("1970-02-30", None),
            ("1970-01-02 25:00", None),
            ("yesterday", None),
            ("", None),
        ] {
            assert_eq!(parse_time_in(text, &TimeZone::UTC), expected, "{text}");
        }
        let now = now();
        assert_eq!(parse_time(&now).map(exact_time), Some(now));
    }

    #[test]
    fn errors_are_explained() {
        let text = error(&ErrorKind::NotFound.into());
        assert_eq!(text, t().err_not_found);
        let text = error(&VfsError::new(ErrorKind::InUse, "word.exe"));
        assert!(text.starts_with(t().err_in_use) && text.ends_with("word.exe"));
        assert_eq!(error(&VfsError::other("odd")), "odd");
        assert_eq!(error(&VfsError::online_only()), t().err_online_only);
    }
}
