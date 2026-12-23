//! Connections, directly or through a proxy server.

use crate::base64;
use ferro_vfs::{ErrorKind, Result, VfsError, names};
use std::{
    fmt,
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs},
    str::FromStr,
    time::Duration,
};

/// How long a server may take to accept a connection.
const CONNECT: Duration = Duration::from_secs(10);
/// The proxy server connects to the other one before it answers.
const ANSWER: Duration = Duration::from_secs(30);
/// Answers of HTTP servers are not longer than this.
const LONGEST: usize = 16 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Http,
    Socks5,
}

/// A proxy server, as the program describes it to plugins. See
/// `ferro_plugin::keys::PROXY`.
#[derive(Clone, PartialEq, Eq)]
pub struct Proxy {
    kind: Kind,
    host: String,
    port: u16,
    /// User and password.
    login: Option<(String, String)>,
}

/// Leaves the password out.
impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {self}", self.kind)
    }
}

impl fmt::Display for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&join(&self.host, self.port))
    }
}

impl FromStr for Proxy {
    type Err = VfsError;

    fn from_str(address: &str) -> Result<Self> {
        // It may contain a password, so it does not become part of the message.
        let parse = || {
            let (scheme, rest) = address.split_once("://")?;
            let kind = match scheme {
                "http" => Kind::Http,
                "socks5" | "socks5h" => Kind::Socks5,
                _ => return None,
            };
            let (login, server) = match rest.trim_end_matches('/').rsplit_once('@') {
                Some((login, server)) => (Some(login), server),
                None => (None, rest.trim_end_matches('/')),
            };
            let login = login.map(|login| {
                let (user, password) = login.split_once(':').unwrap_or((login, ""));
                (unescape(user), unescape(password))
            });
            let (host, port) = match server.strip_prefix('[') {
                Some(server) => server.split_once(']')?,
                None => server.split_at(server.find(':')?),
            };
            let port = port.strip_prefix(':')?.parse().ok()?;
            (!host.is_empty()).then(|| Self {
                kind,
                host: host.to_owned(),
                port,
                login,
            })
        };
        parse().ok_or_else(|| VfsError::other("the address of the proxy server is not valid"))
    }
}

/// Reads the text of an optional value. Empty text means no proxy server.
pub fn parse(address: &str) -> Result<Option<Proxy>> {
    if address.is_empty() {
        return Ok(None);
    }
    address.parse().map(Some)
}

/// Undoes `%xx`.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = (*first == b'%').then(|| after.get(..2)).flatten();
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    names::decode(&bytes)
}

fn join(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Connects to a server, through the proxy server if there is one. That one also
/// looks up the name, because it may know more names than this computer.
pub fn connect(host: &str, port: u16, proxy: Option<&Proxy>) -> Result<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let Some(proxy) = proxy else {
        return Ok(dial(host, port)?);
    };
    // What happens to the proxy server must not be taken for the server.
    let failed = |error: io::Error| match error.get_ref() {
        Some(inner) if inner.is::<VfsError>() => error.into(),
        _ => complain(format!("proxy server {proxy}: {error}")),
    };
    let mut stream = dial(&proxy.host, proxy.port).map_err(failed)?;
    proxy.ask(&mut stream, host, port).map_err(failed)?;
    Ok(stream)
}

fn limit(stream: &TcpStream, time: Option<Duration>) -> io::Result<()> {
    stream.set_read_timeout(time)?;
    stream.set_write_timeout(time)
}

/// Connects to the first address that answers.
fn dial(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::other(complain("the name has no address".into()));
    for address in look_up(host, port)? {
        match TcpStream::connect_timeout(&address, CONNECT) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn look_up(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let addresses = (host, port).to_socket_addrs();
    let addresses = addresses.map_err(|error| io::Error::other(complain(error.to_string())))?;
    Ok(addresses.collect())
}

fn complain(message: String) -> VfsError {
    VfsError::new(ErrorKind::ConnectionFailed, message)
}

impl Proxy {
    /// Something the proxy server has said.
    fn refusal(&self, message: &str) -> io::Error {
        io::Error::other(complain(format!("proxy server {self}: {message}")))
    }

    fn ask(&self, stream: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
        limit(stream, Some(ANSWER))?;
        match self.kind {
            Kind::Http => self.ask_http(stream, host, port),
            Kind::Socks5 => self.ask_socks(stream, host, port),
        }?;
        limit(stream, None)
    }

    /// The method `CONNECT` of HTTP.
    fn ask_http(&self, stream: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
        let to = join(host, port);
        let mut request = format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n");
        if let Some((user, password)) = &self.login {
            let login = base64(format!("{user}:{password}").as_bytes());
            request += &format!("Proxy-Authorization: Basic {login}\r\n");
        }
        request += "\r\n";
        stream.write_all(request.as_bytes())?;

        // Not one byte too many may be read: the server could have begun to speak.
        let mut answer = Vec::new();
        let mut byte = [0];
        while !answer.ends_with(b"\r\n\r\n") && !answer.ends_with(b"\n\n") {
            if answer.len() == LONGEST {
                return Err(self.refusal("this is no HTTP proxy server"));
            }
            stream.read_exact(&mut byte)?;
            answer.push(byte[0]);
        }
        let answer = String::from_utf8_lossy(&answer);
        let status = answer.lines().next().unwrap_or_default();
        let Some(("HTTP/1.0" | "HTTP/1.1", status)) = status.split_once(' ') else {
            return Err(self.refusal("this is no HTTP proxy server"));
        };
        match status.get(..3).unwrap_or_default() {
            code if code.starts_with('2') => Ok(()),
            "407" => Err(self.refusal(self.login_refused())),
            _ => Err(self.refusal(&format!("no connection to {to}: {}", status.trim()))),
        }
    }

    fn login_refused(&self) -> &'static str {
        match self.login {
            Some(_) => "the user or the password is wrong",
            None => "a user and a password are needed",
        }
    }

    /// SOCKS version 5, RFC 1928 and RFC 1929.
    fn ask_socks(&self, stream: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
        const NOTHING: u8 = 0;
        const PASSWORD: u8 = 2;
        let strange = || self.refusal("this is no SOCKS5 proxy server");
        let ways: &[u8] = match self.login {
            Some(_) => &[5, 2, NOTHING, PASSWORD],
            None => &[5, 1, NOTHING],
        };
        stream.write_all(ways)?;
        let mut answer = [0; 2];
        stream.read_exact(&mut answer)?;
        match (answer, &self.login) {
            ([5, NOTHING], _) => {}
            ([5, PASSWORD], Some((user, password))) => {
                let mut request = vec![1];
                for text in [user, password] {
                    let length = u8::try_from(text.len());
                    request.push(length.map_err(|_| self.refusal("the login is too long"))?);
                    request.extend(text.as_bytes());
                }
                stream.write_all(&request)?;
                stream.read_exact(&mut answer)?;
                if answer[1] != 0 {
                    return Err(self.refusal(self.login_refused()));
                }
            }
            ([5, _], _) => return Err(self.refusal(self.login_refused())),
            _ => return Err(strange()),
        }

        let mut request = vec![5, 1, 0];
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            request.push(1);
            request.extend(address.octets());
        } else if let Ok(address) = host.parse::<Ipv6Addr>() {
            request.push(4);
            request.extend(address.octets());
        } else {
            let length = u8::try_from(host.len());
            request.push(3);
            request.push(length.map_err(|_| self.refusal("the name is too long"))?);
            request.extend(host.as_bytes());
        }
        request.extend(port.to_be_bytes());
        stream.write_all(&request)?;

        let mut answer = [0; 4];
        stream.read_exact(&mut answer)?;
        if answer[0] != 5 {
            return Err(strange());
        }
        if answer[1] != 0 {
            let reason = match answer[1] {
                2 => "it is not allowed",
                3 => "the network cannot be reached",
                4 => "the server cannot be reached",
                5 => "the server refused it",
                6 => "the server took too long",
                8 => "this kind of address is not supported",
                _ => "it failed",
            };
            let to = join(host, port);
            return Err(self.refusal(&format!("no connection to {to}: {reason}")));
        }
        // The address on the other side of the proxy server is of no use here.
        let mut length = match answer[3] {
            1 => 4,
            4 => 16,
            3 => {
                let mut length = [0];
                stream.read_exact(&mut length)?;
                usize::from(length[0])
            }
            _ => return Err(strange()),
        };
        length += 2;
        stream.read_exact(&mut [0; 257][..length])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    /// What a proxy server hears, and what it says then.
    type Lines<'a> = &'a [(&'a [u8], &'a [u8])];

    /// Answers `talk`, a list of what is expected and what is said then. Returns the
    /// address, with `login` in it.
    fn proxy(scheme: &str, login: &str, talk: Vec<(Vec<u8>, Vec<u8>)>) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            for (expected, answer) in talk {
                let mut heard = vec![0; expected.len()];
                stream.read_exact(&mut heard).unwrap();
                assert_eq!(heard, expected);
                stream.write_all(&answer).unwrap();
            }
        });
        format!("{scheme}://{login}{address}").parse().unwrap()
    }

    fn talk(talk: Lines) -> Vec<(Vec<u8>, Vec<u8>)> {
        let talk = talk.iter();
        talk.map(|(heard, said)| (heard.to_vec(), said.to_vec()))
            .collect()
    }

    fn message(proxy: &Proxy) -> String {
        let error = connect("inside.example", 22, Some(proxy)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::ConnectionFailed);
        let start = format!("proxy server {proxy}: ");
        error.message.strip_prefix(&start).unwrap().to_owned()
    }

    #[test]
    fn addresses_are_understood() {
        let proxy: Proxy = "http://me%40home:p%3a%2F%25@[2001:db8::1]:3128"
            .parse()
            .unwrap();
        assert_eq!(proxy.host, "2001:db8::1");
        assert_eq!(proxy.port, 3128);
        let login = ("me@home".to_owned(), "p:/%".to_owned());
        assert_eq!(proxy.login, Some(login));
        assert_eq!(format!("{proxy:?}"), "Http [2001:db8::1]:3128");
        let proxy: Proxy = "socks5h://proxy.example:1080/".parse().unwrap();
        assert_eq!((proxy.port, proxy.login), (1080, None));
        for wrong in [
            "proxy.example",
            "ftp://a",
            "http://",
            "http://a:b",
            "http://a",
            "http://[a",
        ] {
            assert!(wrong.parse::<Proxy>().is_err(), "{wrong}");
        }
        assert_eq!(parse("").unwrap(), None);
    }

    #[test]
    fn http_leaves_what_the_server_says() {
        let request = b"CONNECT inside.example:22 HTTP/1.1\r\nHost: inside.example:22\r\n\
            Proxy-Authorization: Basic bWU6c2VzYW1l\r\n\r\n";
        let answer = b"HTTP/1.1 200 Connection established\r\nVia: me\r\n\r\nSSH-2.0";
        let proxy = proxy("http", "me:sesame@", talk(&[(request, answer)]));
        let mut stream = connect("inside.example", 22, Some(&proxy)).unwrap();
        let mut heard = [0; 7];
        stream.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"SSH-2.0");
    }

    #[test]
    fn http_refusals_have_a_reason() {
        let request = b"CONNECT inside.example:22 HTTP/1.1\r\nHost: inside.example:22\r\n\r\n";
        let cases = [
            (
                "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n",
                "a user and a password are needed",
            ),
            (
                "HTTP/1.0 403 Forbidden\r\nServer: x\r\n\r\n",
                "no connection to inside.example:22: 403 Forbidden",
            ),
            ("220 welcome\r\n\r\n", "this is no HTTP proxy server"),
        ];
        for (answer, expected) in cases {
            let proxy = proxy("http", "", talk(&[(request, answer.as_bytes())]));
            assert_eq!(message(&proxy), expected);
        }
    }

    #[test]
    fn socks_leaves_what_the_server_says() {
        let conversation: Lines = &[
            (b"\x05\x02\x00\x02", b"\x05\x02"),
            (b"\x01\x02me\x06sesame", b"\x01\x00"),
            (
                b"\x05\x01\x00\x03\x0einside.example\x00\x16",
                b"\x05\x00\x00\x03\x03abc\x12\x34SSH-2.0",
            ),
        ];
        let proxy = proxy("socks5", "me:sesame@", talk(conversation));
        let mut stream = connect("inside.example", 22, Some(&proxy)).unwrap();
        let mut heard = [0; 7];
        stream.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"SSH-2.0");
    }

    #[test]
    fn socks_gets_addresses_as_they_are() {
        let cases: [(&str, &[u8]); 2] = [
            ("192.0.2.7", b"\x05\x01\x00\x01\xc0\x00\x02\x07\x00\x15"),
            (
                "[2001:db8::1]",
                b"\x05\x01\x00\x04\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01\x00\x15",
            ),
        ];
        for (host, request) in cases {
            let answer = b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00";
            let conversation: Lines = &[(b"\x05\x01\x00", b"\x05\x00"), (request, answer)];
            let proxy = proxy("socks5h", "", talk(conversation));
            connect(host, 21, Some(&proxy)).unwrap();
        }
    }

    #[test]
    fn socks_refusals_have_a_reason() {
        let ask: &[u8] = b"\x05\x01\x00\x03\x0einside.example\x00\x16";
        let cases: [(&str, Lines, &str); 4] = [
            (
                "",
                &[(b"\x05\x01\x00", b"\x05\xff")],
                "a user and a password are needed",
            ),
            (
                "me:wrong@",
                &[
                    (b"\x05\x02\x00\x02", b"\x05\x02"),
                    (b"\x01\x02me\x05wrong", b"\x01\x01"),
                ],
                "the user or the password is wrong",
            ),
            (
                "",
                &[
                    (b"\x05\x01\x00", b"\x05\x00"),
                    (ask, b"\x05\x05\x00\x01\x00\x00\x00\x00\x00\x00"),
                ],
                "no connection to inside.example:22: the server refused it",
            ),
            (
                "",
                &[(b"\x05\x01\x00", b"HTTP/1.1 400 Bad Request")],
                "this is no SOCKS5 proxy server",
            ),
        ];
        for (login, conversation, expected) in cases {
            let proxy = proxy("socks5", login, talk(conversation));
            assert_eq!(message(&proxy), expected);
        }
    }

    #[test]
    fn proxy_servers_that_are_not_there_are_named() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let proxy: Proxy = format!("http://{address}").parse().unwrap();
        assert!(!message(&proxy).is_empty());
    }
}
