//! Files of any kind for other programs of this computer, which read them by HTTP.
//!
//! This is for players. They ask for one part of a film after the other, and this program
//! reads them from a server or an archive. Nobody has to copy the whole film first.

use crate::{
    browser::random_letters,
    door, neighbor,
    request::{Heard, Request, Visitor},
};
use ferro_vfs::{ReadStream, Result, VfsError};
use std::{
    collections::HashMap,
    fmt::Write as _,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    ops::Range,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::Duration,
};

/// Connections at the same time. A player has two or three.
const MAX_VISITORS: usize = 16;
/// What is read from a file at once. Nothing more is read before the other program has
/// taken that.
const BLOCK: usize = 64 << 10;

/// Reads a file from a place on. Whoever makes it decides what to do if that fails for a
/// moment.
pub type Open = dyn Fn(u64) -> Result<ReadStream> + Send + Sync;

/// A door for other programs of this user. Nothing listens before there is one, and it
/// closes when this is dropped.
pub struct Service(Arc<Shared>);

struct Shared {
    port: u16,
    offers: Mutex<HashMap<String, Arc<Offer>>>,
    visitors: AtomicUsize,
    is_over: AtomicBool,
    /// Called when something has happened to an offer.
    notify: Box<dyn Fn() + Send + Sync>,
}

struct Offer {
    size: u64,
    kind: &'static str,
    open: Box<Open>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_over: bool,
    /// How often somebody has begun to read.
    asked: usize,
    failure: Option<VfsError>,
    /// Who reads at the moment.
    readers: Vec<(SocketAddr, TcpStream)>,
}

/// A file that other programs can read as long as this exists.
pub struct Offered {
    service: Arc<Shared>,
    key: String,
    address: String,
    offer: Arc<Offer>,
}

/// The state is right at any time, also after a panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    /// Opens the door, at any port that is free. `notify` is called from other threads.
    pub fn start(notify: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        neighbor::check()?;
        let door = door::open(Ipv4Addr::LOCALHOST.into(), 0)?;
        let shared = Arc::new(Shared {
            port: door.local_addr()?.port(),
            offers: Mutex::default(),
            visitors: AtomicUsize::new(0),
            is_over: AtomicBool::new(false),
            notify: Box::new(notify),
        });
        let inside = shared.clone();
        let name = thread::Builder::new().name("service".into());
        name.spawn(move || receive(&door, &inside))?;
        Ok(Self(shared))
    }

    pub fn port(&self) -> u16 {
        self.0.port
    }

    /// Gives a file of this size an address. Its name is the last part of that, because
    /// players show it.
    pub fn offer(&self, name: &str, size: u64, open: Box<Open>) -> Result<Offered> {
        let key = random_letters()?;
        let address = format!("http://127.0.0.1:{}/{key}/{}", self.0.port, encode(name));
        let offer = Arc::new(Offer {
            size,
            kind: media_type(name).unwrap_or("application/octet-stream"),
            open,
            state: Mutex::default(),
        });
        lock(&self.0.offers).insert(key.clone(), offer.clone());
        Ok(Offered {
            service: self.0.clone(),
            key,
            address,
            offer,
        })
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.0.is_over.store(true, SeqCst);
        for (_, offer) in lock(&self.0.offers).drain() {
            offer.end();
        }
        // The thread at the door waits for somebody.
        let here = SocketAddr::from((Ipv4Addr::LOCALHOST, self.0.port));
        let _ = TcpStream::connect_timeout(&here, Duration::from_secs(1));
    }
}

impl Offered {
    pub fn address(&self) -> &str {
        &self.address
    }

    /// How often somebody has begun to read from it.
    pub fn asked(&self) -> usize {
        lock(&self.offer.state).asked
    }

    /// How many connections read it at the moment.
    pub fn readers(&self) -> usize {
        lock(&self.offer.state).readers.len()
    }

    /// Why reading failed, once.
    pub fn take_failure(&self) -> Option<VfsError> {
        lock(&self.offer.state).failure.take()
    }
}

impl Drop for Offered {
    fn drop(&mut self) {
        lock(&self.service.offers).remove(&self.key);
        self.offer.end();
    }
}

impl Offer {
    /// Closes all connections, so that nobody goes on reading.
    fn end(&self) {
        let mut state = lock(&self.state);
        state.is_over = true;
        for (_, stream) in state.readers.drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Nobody has to know about it if the other program has left in the meantime.
    fn fail(&self, error: VfsError, stream: &TcpStream) {
        let has_left = has_left(stream);
        let mut state = lock(&self.state);
        if !state.is_over && !has_left {
            state.failure = Some(error);
        }
    }
}

/// Whether the other program has closed its connection.
fn has_left(stream: &TcpStream) -> bool {
    let look = || {
        stream.set_nonblocking(true)?;
        let found = stream.peek(&mut [0]);
        stream.set_nonblocking(false)?;
        found
    };
    match look() {
        Ok(count) => count == 0,
        Err(error) => error.kind() != io::ErrorKind::WouldBlock,
    }
}

/// Lets programs in until the service ends.
fn receive(door: &TcpListener, shared: &Arc<Shared>) {
    for stream in door.incoming() {
        if shared.is_over.load(SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // Such as too many open files. Trying again at once would not help.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let Some(seat) = Seat::take(shared) else {
            let _ = send_away(stream);
            continue;
        };
        let name = thread::Builder::new().name("visitor".into());
        // Programs close connections whenever they like, so nobody has to know about that.
        let _ = name.spawn(move || serve(&seat.0, stream));
    }
}

/// One of the connections that there can be at the same time.
struct Seat(Arc<Shared>);

impl Seat {
    fn take(shared: &Arc<Shared>) -> Option<Self> {
        let seat = Self(shared.clone());
        (shared.visitors.fetch_add(1, SeqCst) < MAX_VISITORS).then_some(seat)
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.visitors.fetch_sub(1, SeqCst);
        (self.0.notify)();
    }
}

/// Tells somebody to come back later.
fn send_away(stream: TcpStream) -> io::Result<()> {
    // Without reading the request, the system could throw away the answer.
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut visitor = Visitor::new(stream);
    visitor.listen();
    refuse(&visitor.stream, "503 Service Unavailable", "")
}

/// Answers one request.
fn serve(shared: &Shared, stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_nodelay(true)?;
    let mut visitor = Visitor::new(stream);
    let request = loop {
        match visitor.listen() {
            Heard::Request(request) => break request,
            Heard::Waiting if !shared.is_over.load(SeqCst) => {}
            Heard::Waiting | Heard::Nothing => return Ok(()),
        }
    };
    let stream = visitor.stream;
    // Every user of this computer can get here.
    if !neighbor::is_same_user(&stream)? || !names_this_computer(&request, shared.port) {
        return refuse(&stream, "403 Forbidden", "");
    }
    let is_read = match &*request.method {
        "GET" => true,
        "HEAD" => false,
        _ => return refuse(&stream, "405 Method Not Allowed", "Allow: GET, HEAD\r\n"),
    };
    let key = request
        .target
        .trim_start_matches('/')
        .split(['/', '?'])
        .next();
    let offer = key.and_then(|key| lock(&shared.offers).get(key).cloned());
    let Some(offer) = offer else {
        return refuse(&stream, "404 Not Found", "");
    };
    give(shared, &offer, &request, stream, is_read)
}

/// A page on the web can send the browser here, by a name that leads to this computer. That
/// name is in the request.
fn names_this_computer(request: &Request, port: u16) -> bool {
    let host = request.header("host").unwrap_or_default();
    ["127.0.0.1", "localhost"]
        .map(|name| format!("{name}:{port}"))
        .contains(&host.to_owned())
}

/// Gives a part of a file, or all of it.
fn give(
    shared: &Shared,
    offer: &Offer,
    request: &Request,
    mut stream: TcpStream,
    is_read: bool,
) -> io::Result<()> {
    let size = offer.size;
    // Nobody can have got an older version from here, so nothing is said about versions, and
    // whoever asks for the rest of a certain one gets the whole file.
    let range = request
        .header("range")
        .filter(|_| request.header("if-range").is_none());
    let part = part(range, size);
    if part == Part::Beyond {
        let more = format!("Content-Range: bytes */{size}\r\n");
        return refuse(&stream, "416 Range Not Satisfiable", &more);
    }
    let (status, range) = match part {
        Part::Range(range) => ("206 Partial Content", range),
        _ => ("200 OK", 0..size),
    };
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        offer.kind,
        range.end - range.start,
    );
    if status.starts_with("206") {
        let _ = write!(
            head,
            "Content-Range: bytes {}-{}/{size}\r\n",
            range.start,
            range.end - 1
        );
    }
    head += "\r\n";
    if !is_read {
        stream.write_all(head.as_bytes())?;
        return stream.shutdown(Shutdown::Write);
    }

    let who = stream.peer_addr()?;
    {
        let mut state = lock(&offer.state);
        if state.is_over {
            return Ok(());
        }
        state.asked += 1;
        state.readers.push((who, stream.try_clone()?));
    }
    (shared.notify)();
    let result = send(offer, &mut stream, &head, range);
    lock(&offer.state)
        .readers
        .retain(|(other, _)| *other != who);
    result
}

fn send(offer: &Offer, stream: &mut TcpStream, head: &str, range: Range<u64>) -> io::Result<()> {
    let mut left = range.end - range.start;
    let mut contents: ReadStream = match left {
        0 => Box::new(io::empty()),
        // Before the answer begins, so that it can say that this failed.
        _ => match (offer.open)(range.start) {
            Ok(contents) => contents,
            Err(error) => {
                offer.fail(error, stream);
                return refuse(stream, "502 Bad Gateway", "");
            }
        },
    };
    stream.write_all(head.as_bytes())?;
    let mut block = vec![0; BLOCK];
    while left > 0 {
        let most = left.min(BLOCK as u64) as usize;
        // If less comes than promised, the other program knows that something is missing.
        let len = match contents.read(&mut block[..most]) {
            Ok(0) => break,
            Ok(len) => len,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                offer.fail(error.into(), stream);
                break;
            }
        };
        stream.write_all(&block[..len])?;
        left -= len as u64;
    }
    stream.shutdown(Shutdown::Write)
}

/// Answers without contents.
fn refuse(mut stream: &TcpStream, status: &str, more: &str) -> io::Result<()> {
    let head = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n{more}Connection: close\r\n\r\n");
    stream.write_all(head.as_bytes())?;
    stream.shutdown(Shutdown::Write)
}

#[derive(Debug, PartialEq)]
enum Part {
    Whole,
    Range(Range<u64>),
    /// There is nothing at that place.
    Beyond,
}

/// What a program asks for, see RFC 9110, 14. What makes no sense, and several parts at once,
/// are like no wish at all.
fn part(range: Option<&str>, size: u64) -> Part {
    let wish = range.and_then(|range| range.trim().strip_prefix("bytes="));
    let Some((first, last)) = wish.and_then(|wish| wish.trim().split_once('-')) else {
        return Part::Whole;
    };
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // Nothing is as large as what does not fit in a number.
    let number = |text: &str| text.parse().unwrap_or(u64::MAX);
    let range = match (first, last) {
        ("", count) if is_number(count) => size.saturating_sub(number(count))..size,
        (first, "") if is_number(first) => number(first)..size,
        (first, last) if is_number(first) && is_number(last) && number(first) <= number(last) => {
            number(first)..number(last).saturating_add(1).min(size)
        }
        _ => return Part::Whole,
    };
    match range.start < range.end {
        true => Part::Range(range),
        false => Part::Beyond,
    }
}

/// Writes a name so that it can be the part of an address.
fn encode(name: &str) -> String {
    let mut text = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            text.push(byte.into());
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

/// What a film or a piece of music is called on the web. `None` for all other files.
pub fn media_type(name: &str) -> Option<&'static str> {
    let (_, ending) = name.rsplit_once('.')?;
    Some(match &*ending.to_ascii_lowercase() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" | "divx" => "video/x-msvideo",
        "mov" | "qt" => "video/quicktime",
        "wmv" | "asf" => "video/x-ms-wmv",
        "flv" | "f4v" => "video/x-flv",
        "mpg" | "mpeg" | "vob" | "m2v" => "video/mpeg",
        "mts" | "m2ts" => "video/mp2t",
        "3gp" | "3g2" => "video/3gpp",
        "ogv" | "ogm" => "video/ogg",
        "rm" | "rmvb" => "application/vnd.rn-realmedia",
        "mp3" | "mp2" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "wma" => "audio/x-ms-wma",
        "aif" | "aiff" => "audio/aiff",
        "ape" => "audio/x-ape",
        "mka" => "audio/x-matroska",
        "ac3" => "audio/ac3",
        "dts" => "audio/vnd.dts",
        "wv" => "audio/x-wavpack",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
