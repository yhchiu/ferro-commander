//! The way back from the browser, for logins on the page of a service. See RFC 8252.

use crate::base64;
use ferro_vfs::{ErrorKind, Result, VfsError};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    collections::BTreeMap,
    io::{ErrorKind::WouldBlock, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

/// Browsers open connections that they do not use in the end.
const PATIENCE: Duration = Duration::from_secs(10);
const MAX_VISITORS: usize = 16;
/// Bytes of a request.
const MAX_REQUEST: usize = 32 << 10;

/// Letters that cannot be guessed, and that can be part of an address.
pub fn random_letters() -> Result<String> {
    let mut bytes = [0; 32];
    let filled = SystemRandom::new().fill(&mut bytes);
    filled.map_err(|_| VfsError::other("the system has no random numbers"))?;
    Ok(for_address(&bytes))
}

/// Letters for bytes that can be part of an address, as in RFC 7636.
pub fn for_address(bytes: &[u8]) -> String {
    let text = base64(bytes).replace('+', "-").replace('/', "_");
    text.trim_end_matches('=').to_owned()
}

/// Where a service sends the browser when the user is done. It has to be registered
/// there.
#[derive(Debug, Clone, Copy)]
pub struct WayBack {
    /// `127.0.0.1`, or `localhost` if the service insists on that.
    pub host: &'static str,
    /// 0 for any that is free.
    pub port: u16,
    pub path: &'static str,
}

/// What the browser brought: the parameters of the address that it was sent to.
pub type Parameters = BTreeMap<String, String>;

/// Waits for the browser at an address of this computer.
pub struct Browser {
    doors: Vec<TcpListener>,
    visitors: Vec<Visitor>,
    path: &'static str,
    address: String,
    state: String,
}

struct Visitor {
    stream: TcpStream,
    request: Vec<u8>,
    since: Instant,
}

impl Browser {
    pub fn new(way: WayBack) -> Result<Self> {
        let first = TcpListener::bind((Ipv4Addr::LOCALHOST, way.port))?;
        let port = first.local_addr()?.port();
        let mut doors = vec![first];
        if way.host == "localhost" {
            // Some browsers only try this one, and some computers do not have it.
            doors.extend(TcpListener::bind((Ipv6Addr::LOCALHOST, port)));
        }
        for door in &doors {
            door.set_nonblocking(true)?;
        }
        Ok(Self {
            doors,
            visitors: Vec::new(),
            path: way.path,
            address: format!("http://{}:{port}{}", way.host, way.path),
            state: random_letters()?,
        })
    }

    /// Where the service has to send the browser.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// What the service has to pass on as `state`. Nobody else knows it, so whoever
    /// brings something else does not come from there.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Looks whether the browser is back, without waiting. Has to be called several
    /// times a second.
    pub fn poll(&mut self) -> Option<Parameters> {
        for door in &self.doors {
            while self.visitors.len() < MAX_VISITORS
                && let Ok((stream, _)) = door.accept()
            {
                if stream.set_nonblocking(true).is_ok() {
                    self.visitors.push(Visitor {
                        stream,
                        request: Vec::new(),
                        since: Instant::now(),
                    });
                }
            }
        }
        let mut waiting = Vec::new();
        for mut visitor in std::mem::take(&mut self.visitors) {
            match visitor.read() {
                Some(true) => {
                    let request = String::from_utf8_lossy(&visitor.request).into_owned();
                    let (status, found) = self.judge(&request);
                    // Whether the page arrives does not matter.
                    let _ = answer(visitor.stream, status, &request);
                    if found.is_some() {
                        return found;
                    }
                }
                Some(false) => waiting.push(visitor),
                None => {}
            }
        }
        self.visitors = waiting;
        None
    }

    /// What to answer, and what the browser brought if it is the right one.
    fn judge(&self, request: &str) -> (Status, Option<Parameters>) {
        let mut words = request.split(' ');
        let (method, target) = (words.next(), words.next().unwrap_or_default());
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        // An address without a path has one in the request.
        if method != Some("GET") || path.trim_matches('/') != self.path.trim_matches('/') {
            return (Status::NotFound, None);
        }
        let found = parameters(query);
        if found.get("state") != Some(&self.state) {
            return (Status::Wrong, None);
        }
        if found.contains_key("error") {
            (Status::Refused, Some(found))
        } else {
            (Status::Done, Some(found))
        }
    }
}

impl Visitor {
    /// Whether the request is complete. `None` if it never will be.
    fn read(&mut self) -> Option<bool> {
        let mut block = [0; 4096];
        loop {
            match self.stream.read(&mut block) {
                Ok(0) => return None,
                Ok(len) => self.request.extend_from_slice(&block[..len]),
                Err(error) if error.kind() == WouldBlock => {
                    return (self.since.elapsed() < PATIENCE).then_some(false);
                }
                Err(_) => return None,
            }
            if self.request.windows(4).any(|end| end == b"\r\n\r\n") {
                return Some(true);
            }
            if self.request.len() > MAX_REQUEST {
                return None;
            }
        }
    }
}

/// The parameters of an address, or of a form.
fn parameters(query: &str) -> Parameters {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    let pairs = pairs.map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (decode(key), decode(value))
    });
    pairs.collect()
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, others @ ..] = rest {
        let code = others.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|code| str::from_utf8(code).ok());
        if let Some(byte) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            bytes.push(byte);
            rest = &others[2..];
        } else {
            bytes.push(if *first == b'+' { b' ' } else { *first });
            rest = others;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Done,
    Refused,
    Wrong,
    NotFound,
}

/// Shows a page in the browser.
fn answer(mut stream: TcpStream, status: Status, request: &str) -> std::io::Result<()> {
    let mut lines = request.lines().map(str::to_ascii_lowercase);
    let is_chinese = lines.any(|line| {
        let languages = line.strip_prefix("accept-language:");
        languages.is_some_and(|languages| languages.trim().starts_with("zh"))
    });
    let (code, english, chinese) = match status {
        Status::Done => (
            "200 OK",
            "Done. You can close this page and go back to Ferro Commander.",
            "完成。可以關閉這個網頁，回到 Ferro Commander。",
        ),
        Status::Refused => (
            "200 OK",
            "Ferro Commander did not get access. You can close this page.",
            "Ferro Commander 沒有取得存取權。可以關閉這個網頁。",
        ),
        Status::Wrong => (
            "400 Bad Request",
            "This does not belong to the login that Ferro Commander is waiting for.",
            "這不是 Ferro Commander 正在等候的登入。",
        ),
        Status::NotFound => ("404 Not Found", "There is nothing here.", "這裡沒有東西。"),
    };
    let text = if is_chinese { chinese } else { english };
    let page = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Ferro Commander</title>\
         <meta name=\"viewport\" content=\"width=device-width\"><meta name=\"color-scheme\" \
         content=\"light dark\"><link rel=\"icon\" href=\"data:,\"></head><body style=\"font: \
         18px system-ui, sans-serif; margin: 20vh auto; max-width: 30em; padding: 0 1em; \
         text-align: center\"><p>{text}</p></body></html>"
    );
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    write!(
        stream,
        "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
        page.len()
    )?;
    stream.flush()?;
    stream.shutdown(std::net::Shutdown::Write)
}

/// What a service says instead of a code, as a failure of the login.
pub fn refusal(found: &Parameters) -> Option<VfsError> {
    let error = found.get("error")?;
    let about = found.get("error_description").unwrap_or(error);
    Some(if error == "access_denied" {
        VfsError::new(ErrorKind::Cancelled, about)
    } else {
        VfsError::other(about)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY: WayBack = WayBack {
        host: "127.0.0.1",
        port: 0,
        path: "/back",
    };

    /// Goes to an address like a browser, and returns the answer.
    fn visit(browser: &mut Browser, target: &str, more: &str) -> (Option<Parameters>, String) {
        let mut stream = connect(browser);
        write!(stream, "GET {target} HTTP/1.1\r\nHost: here\r\n").unwrap();
        // Requests may come in pieces.
        assert!(browser.poll().is_none());
        write!(stream, "{more}\r\n").unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let (mut found, mut text) = (None, Vec::new());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            found = found.or(browser.poll());
            match stream.read_to_end(&mut text) {
                Ok(_) => break,
                Err(error) => assert!(
                    matches!(error.kind(), WouldBlock | std::io::ErrorKind::TimedOut),
                    "{error}"
                ),
            }
        }
        (found, String::from_utf8(text).unwrap())
    }

    fn connect(browser: &Browser) -> TcpStream {
        let address = browser.address().strip_prefix("http://").unwrap();
        TcpStream::connect(address.split('/').next().unwrap()).unwrap()
    }

    #[test]
    fn only_the_right_visitor_ends_the_waiting() {
        let mut browser = Browser::new(WAY).unwrap();
        // This one never says anything.
        let _silent = connect(&browser);
        let (found, page) = visit(&mut browser, "/favicon.ico", "");
        assert!(
            found.is_none() && page.starts_with("HTTP/1.1 404 "),
            "{page}"
        );
        for target in [
            "/back",
            "/back?code=1",
            "/back?code=1&state=",
            "/back?code=1&state=x",
        ] {
            let (found, page) = visit(&mut browser, target, "");
            assert!(
                found.is_none() && page.starts_with("HTTP/1.1 400 "),
                "{page}"
            );
        }
        let target = format!("/back?code=a%2Fb+c%&state={}", browser.state());
        let (found, page) = visit(&mut browser, &target, "Accept-Language: zh-TW,zh;q=0.9\r\n");
        assert_eq!(found.unwrap()["code"], "a/b c%");
        assert!(
            page.starts_with("HTTP/1.1 200 ") && page.contains("完成"),
            "{page}"
        );
    }

    #[test]
    fn every_login_has_a_state_of_its_own() {
        let [first, second] = [(); 2].map(|()| Browser::new(WAY).unwrap());
        assert_ne!(first.state(), second.state());
        assert_eq!(first.state().len(), 43);
        assert_ne!(first.address(), second.address());
        assert!(first.address().ends_with("/back"));
        assert_eq!(for_address(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn refusals_are_told_apart() {
        let mut browser = Browser::new(WayBack {
            host: "localhost",
            path: "",
            ..WAY
        })
        .unwrap();
        let mut refuse = |error: &str| {
            let target = format!("/?error={error}&state={}", browser.state());
            let (found, page) = visit(&mut browser, &target, "Accept-Language: de\r\n");
            assert!(page.contains("did not get access"), "{page}");
            refusal(&found.unwrap()).unwrap()
        };
        assert_eq!(refuse("access_denied").kind, ErrorKind::Cancelled);
        let refusal = refuse("invalid_scope&error_description=No+such+scope");
        assert_eq!(refusal.kind, ErrorKind::Other);
        assert_eq!(refusal.message, "No such scope");
    }

    #[test]
    fn whoever_asks_for_too_much_is_sent_away() {
        let mut browser = Browser::new(WAY).unwrap();
        let mut stream = connect(&browser);
        for _ in 0..12 {
            stream.write_all(&[b'x'; 4096]).unwrap_or_default();
            assert!(browser.poll().is_none());
        }
        let start = Instant::now();
        while !browser.visitors.is_empty() {
            assert!(browser.poll().is_none());
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }
}
