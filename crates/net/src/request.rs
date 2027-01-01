//! What other programs of this computer ask for with HTTP.

use std::{
    io::{
        ErrorKind::{Interrupted, TimedOut, WouldBlock},
        Read,
    },
    net::TcpStream,
    time::{Duration, Instant},
};

/// Programs open connections that they do not use in the end.
const PATIENCE: Duration = Duration::from_secs(10);
/// Bytes of a request.
const MAX_REQUEST: usize = 32 << 10;

/// Somebody who may not have said everything yet.
pub struct Visitor {
    pub stream: TcpStream,
    heard: Vec<u8>,
    since: Instant,
}

pub enum Heard {
    Request(Request),
    /// The rest may still come.
    Waiting,
    /// It never will.
    Nothing,
}

impl Visitor {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            heard: Vec::new(),
            since: Instant::now(),
        }
    }

    /// Takes what has arrived, and waits for more as long as the stream does.
    pub fn listen(&mut self) -> Heard {
        let mut block = [0; 4096];
        loop {
            match self.stream.read(&mut block) {
                Ok(0) => return Heard::Nothing,
                Ok(len) => self.heard.extend_from_slice(&block[..len]),
                Err(error) if error.kind() == Interrupted => {}
                Err(error) if matches!(error.kind(), WouldBlock | TimedOut) => {
                    return match self.since.elapsed() < PATIENCE {
                        true => Heard::Waiting,
                        false => Heard::Nothing,
                    };
                }
                Err(_) => return Heard::Nothing,
            }
            if self.heard.windows(4).any(|end| end == b"\r\n\r\n") {
                let text = String::from_utf8_lossy(&self.heard);
                return Heard::Request(Request::new(&text));
            }
            if self.heard.len() > MAX_REQUEST || self.since.elapsed() > PATIENCE {
                return Heard::Nothing;
            }
        }
    }
}

/// The beginning of a request. What may come after it does not matter here.
#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    /// The path and everything after it, as it was sent.
    pub target: String,
    /// With names in small letters.
    headers: Vec<(String, String)>,
}

impl Request {
    fn new(text: &str) -> Self {
        let mut lines = text.split("\r\n");
        let mut words = lines.next().unwrap_or_default().split(' ');
        let mut word = || words.next().unwrap_or_default().to_owned();
        let headers = lines.take_while(|line| !line.is_empty());
        let headers = headers.filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.to_ascii_lowercase(), value.trim().to_owned()))
        });
        Self {
            method: word(),
            target: word(),
            headers: headers.collect(),
        }
    }

    /// The value of a header. The name has to be in small letters.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut headers = self.headers.iter();
        headers
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_taken_apart() {
        let text = "GET /a%20b?c=d HTTP/1.1\r\nHost: 127.0.0.1:80\r\nnonsense\r\nRANGE:bytes=1-\r\n\
                    \r\nRange: bytes=2-";
        let request = Request::new(text);
        assert_eq!((&*request.method, &*request.target), ("GET", "/a%20b?c=d"));
        assert_eq!(request.header("host"), Some("127.0.0.1:80"));
        assert_eq!(request.header("range"), Some("bytes=1-"));
        assert_eq!(request.header("nonsense"), None);
        let nothing = Request::new("\r\n\r\n");
        assert_eq!((&*nothing.method, &*nothing.target), ("", ""));
    }
}
