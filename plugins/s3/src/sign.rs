//! Proves with every request who sends it, without sending the secret key. This is
//! version 4 of the signatures of Amazon, which everybody else uses too.

use ferro_plugin::vfs::names;
use ring::{digest, hmac};
use std::{
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

/// Who sends the requests.
pub struct Login {
    pub key: String,
    pub secret: String,
}

/// What the signature is about. Everything is written as it is in the request.
pub struct Subject<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    /// Names in small letters, with their values. They are sorted by name.
    pub headers: &'a [(String, String)],
    /// Checksum of the contents, or what stands for it.
    pub payload: &'a str,
    pub region: &'a str,
}

/// A moment as `20130524T000000Z`.
pub fn time_stamp(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = date(days);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// Year, month and day of a day after the first one of 1970.
fn date(days: i64) -> (i64, i64, i64) {
    // The year begins in March here, so that leap days are at the end.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// Days from the first one of 1970 to a date.
pub fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let of_era = year.rem_euclid(400);
    let month = (month + 9) % 12;
    let of_year = (153 * month + 2) / 5 + day - 1;
    let days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    year.div_euclid(400) * 146_097 + days - 719_468
}

/// Seconds since the beginning of 1970, by the clock of this computer.
pub fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs() as i64)
}

/// Writes text the way it stands in an address. Slashes are left alone.
pub fn encode(text: &str) -> String {
    escape(&names::encode(text), b"/-._~")
}

/// The same, but slashes are replaced too.
pub fn encode_value(text: &str) -> String {
    escape(&names::encode(text), b"-._~")
}

fn escape(bytes: &[u8], allowed: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || allowed.contains(&byte) {
            text.push(byte.into());
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The checksum of contents.
pub fn checksum(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn keyed(key: &[u8], data: &str) -> hmac::Tag {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, data.as_bytes())
}

impl Login {
    /// The header that proves it. `time` is what the header `x-amz-date` says.
    pub fn sign(&self, subject: &Subject, time: &str) -> String {
        let mut headers: Vec<_> = subject.headers.iter().collect();
        headers.sort();
        let names: Vec<_> = headers.iter().map(|(name, _)| name.as_str()).collect();
        let names = names.join(";");
        let mut request = format!("{}\n{}\n{}\n", subject.method, subject.path, subject.query);
        for (name, value) in headers {
            let words: Vec<_> = value.split_ascii_whitespace().collect();
            let _ = writeln!(request, "{name}:{}", words.join(" "));
        }
        let _ = write!(request, "\n{names}\n{}", subject.payload);

        let day = &time[..8];
        let scope = format!("{day}/{}/s3/aws4_request", subject.region);
        let summary = format!(
            "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
            checksum(request.as_bytes())
        );
        let mut key = keyed(format!("AWS4{}", self.secret).as_bytes(), day);
        for part in [subject.region, "s3", "aws4_request", &summary] {
            key = keyed(key.as_ref(), part);
        }
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
            self.key,
            hex(key.as_ref())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples in the documentation of Amazon.
    #[test]
    fn signatures_are_right() {
        let login = Login {
            key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        };
        let time = "20130524T000000Z";
        let nothing = checksum(b"");
        let sign = |method, path, query, payload: &str, more: &[(&str, &str)]| {
            let mut headers = vec![
                ("host", "examplebucket.s3.amazonaws.com"),
                ("x-amz-content-sha256", payload),
                ("x-amz-date", time),
            ];
            headers.extend(more);
            let headers = headers.into_iter();
            let headers: Vec<_> = headers.map(|(n, v)| (n.to_owned(), v.to_owned())).collect();
            let subject = Subject {
                method,
                path,
                query,
                headers: &headers,
                payload,
                region: "us-east-1",
            };
            let header = login.sign(&subject, time);
            header.rsplit_once('=').unwrap().1.to_owned()
        };
        let range = [("range", "bytes=0-9")];
        assert_eq!(
            sign("GET", "/test.txt", "", &nothing, &range),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        let more = [
            ("date", "Fri, 24 May 2013 00:00:00 GMT"),
            ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
        ];
        let path = encode("/test$file.text");
        let payload = checksum(b"Welcome to Amazon S3.");
        assert_eq!(
            sign("PUT", &path, "", &payload, &more),
            "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
        assert_eq!(
            sign("GET", "/", "max-keys=2&prefix=J", &nothing, &[]),
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        );
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(time_stamp(0), "19700101T000000Z");
        assert_eq!(time_stamp(1_369_353_600), "20130524T000000Z");
        assert_eq!(time_stamp(951_827_696), "20000229T123456Z");
        assert_eq!(time_stamp(-1), "19691231T235959Z");
        for day in (-200_000..200_000).step_by(37) {
            let (year, month, date) = date(day);
            assert_eq!(days(year, month, date), day);
        }
    }

    #[test]
    fn special_characters_are_escaped() {
        assert_eq!(encode("/a b/+&中~"), "/a%20b/%2B%26%E4%B8%AD~");
        assert_eq!(encode_value("a/b"), "a%2Fb");
    }
}
