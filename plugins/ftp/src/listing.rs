//! Turns the answers of `MLSD`, `MLST` and `LIST` into entries.

use ferro_plugin::vfs::{Entry, Kind};
use jiff::civil::DateTime;

/// Parses `type=file;size=12;modify=20240131101500; name`. Returns `None` for
/// lines that describe the folder itself or its parent.
pub fn parse_mlsx(line: &str) -> Option<Entry> {
    // RFC 3659 separates the facts from the name by the first space. Names may
    // contain any character, including semicolons.
    let (facts, name) = line.trim_end_matches(['\r', '\n']).split_once(' ')?;
    // MLST answers with a full path.
    let name = name
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())?;
    let mut entry = Entry::new(name, Kind::File);
    for fact in facts.split(';') {
        let Some((key, value)) = fact.split_once('=') else {
            continue;
        };
        match key.to_ascii_lowercase().as_str() {
            "type" => {
                let lower = value.to_ascii_lowercase();
                entry.kind = match lower.as_str() {
                    "file" => Kind::File,
                    "dir" => Kind::Dir,
                    "cdir" | "pdir" => return None,
                    _ if lower.contains("slink") || lower.contains("symlink") => {
                        entry.link_target =
                            value.split_once(':').map(|(_, target)| target.to_owned());
                        Kind::LinkToFile
                    }
                    _ => Kind::Other,
                };
            }
            "size" => entry.size = value.parse().unwrap_or(0),
            "modify" => entry.modified = parse_time(value),
            "unix.mode" => {
                // Some servers that are written in Python have `0o755` here.
                let digits = value.strip_prefix("0o").unwrap_or(value);
                entry.mode = u32::from_str_radix(digits, 8).ok().map(|m| m & 0o7777);
            }
            _ => {}
        }
    }
    if entry.kind == Kind::Dir {
        entry.size = 0;
    }
    Some(entry)
}

/// Parses one line of `LIST`, in the format of either Unix or Windows servers.
/// `now` supplies the year where a line leaves it out.
pub fn parse_list(line: &str, now: DateTime) -> Option<Entry> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }
    let entry = if line.starts_with(|c: char| c.is_ascii_digit()) {
        parse_windows(line)
    } else {
        parse_unix(line, now)
    };
    if entry.is_none() {
        log::warn!("cannot understand the listing line {line:?}");
    }
    entry.filter(|entry| !matches!(entry.name.as_str(), "." | ".."))
}

/// Splits off the next word. The rest still has the space that follows it.
fn word<'a>(text: &mut &'a str) -> Option<&'a str> {
    let trimmed = text.trim_start_matches(' ');
    let end = trimmed.find(' ').unwrap_or(trimmed.len());
    let (word, rest) = trimmed.split_at(end);
    *text = rest;
    (!word.is_empty()).then_some(word)
}

/// Parses `-rw-r--r-- 1 owner group 1234 Jan 31 10:15 name`. Some servers leave
/// out the number of links or the group, so the date is what to look for.
fn parse_unix(line: &str, now: DateTime) -> Option<Entry> {
    let mut rest = line;
    let permissions = word(&mut rest)?;
    let kind = match permissions.as_bytes().first()? {
        b'-' => Kind::File,
        b'd' => Kind::Dir,
        b'l' => Kind::LinkToFile,
        b'b' | b'c' | b'p' | b's' => Kind::Other,
        _ => return None,
    };
    let mut candidate = word(&mut rest)?;
    let (size, modified) = loop {
        let next = word(&mut rest)?;
        let mut after = rest;
        if let (Some(month), Ok(bytes)) = (month(next), candidate.parse())
            && let (Some(day), Some(time)) = (word(&mut after), word(&mut after))
            && let Some(date) = unix_date(month, day, time, now)
        {
            rest = after;
            break (bytes, Some(date));
        }
        candidate = next;
    };
    // Exactly one space separates the name; more belong to it.
    let mut name = rest.strip_prefix(' ')?;
    let mut link_target = None;
    if kind == Kind::LinkToFile
        && let Some((link, target)) = name.split_once(" -> ")
    {
        (name, link_target) = (link, Some(target.to_owned()));
    }
    if name.is_empty() {
        return None;
    }
    Some(Entry {
        size: if kind == Kind::Dir { 0 } else { size },
        modified,
        mode: mode(permissions),
        link_target,
        ..Entry::new(name, kind)
    })
}

fn month(text: &str) -> Option<i8> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let text = text.to_ascii_lowercase();
    MONTHS
        .iter()
        .position(|month| *month == text)
        .map(|index| index as i8 + 1)
}

/// `time` is either a year or, for recent files, a time of day.
fn unix_date(month: i8, day: &str, time: &str, now: DateTime) -> Option<i64> {
    let day = day.parse().ok()?;
    let Some((hour, minute)) = time.split_once(':') else {
        return to_millis(DateTime::new(time.parse().ok()?, month, day, 0, 0, 0, 0).ok()?);
    };
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    let date = |year| DateTime::new(year, month, day, hour, minute, 0, 0).ok();
    // Allow for a server whose clock or time zone is ahead.
    let latest = now.checked_add(jiff::Span::new().days(1)).ok()?;
    let this_year = date(now.year()).filter(|date| *date <= latest);
    to_millis(this_year.or_else(|| date(now.year() - 1))?)
}

/// Asks for the permissions, too, if a server only tells them on demand. `offered` is what
/// it can tell, such as `size*;modify*;UNIX.mode;`, with a mark for what it tells already.
pub fn with_mode(offered: &str) -> Option<String> {
    let facts = || offered.split(';').map(str::trim);
    let mode = facts().find(|fact| fact.eq_ignore_ascii_case("UNIX.mode"))?;
    let told = facts().filter_map(|fact| fact.strip_suffix('*'));
    Some(told.chain([mode]).map(|fact| format!("{fact};")).collect())
}

/// Turns `-rwxr-x---` into its number.
fn mode(permissions: &str) -> Option<u32> {
    let bits = permissions.as_bytes().get(1..10)?;
    Some(bits.iter().enumerate().fold(0, |mode, (index, flag)| {
        let is_set = !matches!(flag, b'-' | b'S' | b'T');
        // The place of `x` tells about another bit as well.
        let special = match flag {
            b's' | b'S' if index == 2 => 0o4000,
            b's' | b'S' if index == 5 => 0o2000,
            b't' | b'T' if index == 8 => 0o1000,
            _ => 0,
        };
        mode | special | u32::from(is_set) << (8 - index)
    }))
}

/// Parses `01-31-20  10:15AM       <DIR>          name` and the variant with a
/// year of four digits.
fn parse_windows(line: &str) -> Option<Entry> {
    let mut rest = line;
    let (date, time, size) = (word(&mut rest)?, word(&mut rest)?, word(&mut rest)?);
    let mut parts = date.split('-').map(|part| part.parse::<i16>().ok());
    let (month, day, year) = (parts.next()??, parts.next()??, parts.next()??);
    let year = match year {
        0..70 => year + 2000,
        70..100 => year + 1900,
        _ => year,
    };
    let (hour, minute) = time.get(..5)?.split_once(':')?;
    let hour: i8 = hour.parse().ok()?;
    let hour = match time.get(5..) {
        Some("PM") if hour < 12 => hour + 12,
        Some("AM") if hour == 12 => 0,
        _ => hour,
    };
    let (month, day) = (i8::try_from(month).ok()?, i8::try_from(day).ok()?);
    let modified = DateTime::new(year, month, day, hour, minute.parse().ok()?, 0, 0).ok();
    let modified = modified.and_then(to_millis);
    if size == "<DIR>" {
        // The column is padded, so spaces in front cannot be told apart.
        return Some(Entry {
            modified,
            ..Entry::new(rest.trim_start(), Kind::Dir)
        });
    }
    let size = size.parse().ok()?;
    Some(Entry {
        modified,
        size,
        ..Entry::new(rest.strip_prefix(' ')?, Kind::File)
    })
}

fn to_millis(time: DateTime) -> Option<i64> {
    Some(
        time.to_zoned(jiff::tz::TimeZone::UTC)
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

/// Parses `YYYYMMDDHHMMSS[.sss]` in UTC into milliseconds since the epoch.
pub fn parse_time(text: &str) -> Option<i64> {
    let digits = text.trim().split('.').next()?;
    let time = jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", digits).ok()?;
    Some(
        time.to_zoned(jiff::tz::TimeZone::UTC)
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

/// The inverse of [`parse_time`].
pub fn format_time(millis: i64) -> Option<String> {
    let time = jiff::Timestamp::from_millisecond(millis).ok()?;
    Some(time.strftime("%Y%m%d%H%M%S").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_are_asked_for_if_the_server_can_tell_them() {
        let asked = with_mode("type*;perm*;size*;modify*;unique;unix.mode;unix.uid;");
        assert_eq!(asked.unwrap(), "type;perm;size;modify;unix.mode;");
        assert_eq!(with_mode("type*;size*;modify*;UNIX.mode*;"), None);
        assert_eq!(with_mode("Type*;Size*;Modify*"), None);
    }

    #[test]
    fn machine_listings() {
        let line = "type=file;size=1024;modify=20240131101500;UNIX.mode=0644; my; file.txt\r\n";
        let entry = parse_mlsx(line).unwrap();
        assert_eq!(
            (entry.name.as_str(), entry.kind),
            ("my; file.txt", Kind::File)
        );
        assert_eq!((entry.size, entry.mode), (1024, Some(0o644)));
        assert_eq!(entry.modified, Some(1_706_696_100_000));

        assert_eq!(
            parse_mlsx("Type=dir;Size=4096; sub").unwrap().kind,
            Kind::Dir
        );
        let entry = parse_mlsx("type=dir;unix.mode=0o755; sub").unwrap();
        assert_eq!(entry.mode, Some(0o755));
        assert_eq!(parse_mlsx("type=cdir; /pub"), None);
        assert_eq!(
            parse_mlsx("type=dir; /pub/incoming").unwrap().name,
            "incoming"
        );
        let link = parse_mlsx("type=OS.unix=slink:/data/x; link").unwrap();
        assert_eq!(
            (link.kind, link.link_target.as_deref()),
            (Kind::LinkToFile, Some("/data/x"))
        );
        assert_eq!(parse_mlsx("garbage"), None);
    }

    fn list(line: &str) -> Option<Entry> {
        parse_list(line, DateTime::constant(2024, 3, 1, 12, 0, 0, 0))
    }

    #[test]
    fn unix_listings() {
        let entry = list("-rw-r-----  1 ftp ftp  1234 Jan 31  2020 報告 final.pdf").unwrap();
        assert_eq!((entry.name.as_str(), entry.size), ("報告 final.pdf", 1234));
        assert_eq!((entry.kind, entry.mode), (Kind::File, Some(0o640)));
        assert_eq!(entry.modified, Some(1_580_428_800_000));
        assert_eq!(
            list("drwxr-xr-x 2 0 0 4096 Jan 01 2020 pub").unwrap().kind,
            Kind::Dir
        );
        let link = list("lrwxrwxrwx 1 0 0 7 Jan 01 2020 latest -> v1.2.3").unwrap();
        assert_eq!(
            (link.name.as_str(), link.kind),
            ("latest", Kind::LinkToFile)
        );
        assert_eq!(link.link_target.as_deref(), Some("v1.2.3"));
        assert_eq!(list("total 12"), None);
        assert_eq!(list("drwxr-xr-x 2 0 0 4096 Jan 01 2020 .."), None);
        assert_eq!(list("nonsense"), None);
    }

    #[test]
    fn unix_variants() {
        let name = |line| list(line).unwrap().name;
        assert_eq!(
            name("-rw-r--r-- 1 u g 1 Jan 01 2020   two spaces  "),
            "  two spaces  "
        );
        // Without a group, and with an owner that is a month.
        assert_eq!(name("-rw-r--r-- 1 may 5 Jan 01 2020 a"), "a");
        assert_eq!(name("-rw-r--r--+ 1 u g 9999999999 Jan 01 2020 big"), "big");
        assert_eq!(
            list("-rwsr-xr-T 1 u g 1 Jan 01 2020 x").unwrap().mode,
            Some(0o5754)
        );
    }

    #[test]
    fn a_missing_year_is_the_latest_possible_one() {
        let year = |line| {
            let millis = list(line).unwrap().modified.unwrap();
            format_time(millis).unwrap()[..4].to_owned()
        };
        assert_eq!(year("-rw-r--r-- 1 u g 1 Feb 28 10:00 a"), "2024");
        assert_eq!(year("-rw-r--r-- 1 u g 1 Mar  2 10:00 a"), "2024");
        assert_eq!(year("-rw-r--r-- 1 u g 1 Dec 24 10:00 a"), "2023");
    }

    #[test]
    fn windows_listings() {
        let dir = list("01-31-20  10:15AM       <DIR>          Public Files").unwrap();
        assert_eq!((dir.name.as_str(), dir.kind), ("Public Files", Kind::Dir));
        let file = list("01-31-2020  12:15AM              5120 setup.exe").unwrap();
        assert_eq!((file.size, file.mode), (5120, None));
        assert_eq!(
            format_time(file.modified.unwrap()).unwrap(),
            "20200131001500"
        );
    }

    #[test]
    fn times_round_trip() {
        let millis = parse_time("20240229235959.123").unwrap();
        assert_eq!(format_time(millis).unwrap(), "20240229235959");
        assert_eq!(parse_time("not a time"), None);
    }
}
