use super::*;
use std::{
    collections::BTreeMap,
    sync::atomic::AtomicU64,
    time::{Duration, Instant},
};

/// What is at each place of the files here.
fn byte(at: u64) -> u8 {
    (at ^ (at >> 8) ^ (at >> 17) ^ (at >> 31)) as u8
}

fn bytes(range: Range<u64>) -> Vec<u8> {
    range.map(byte).collect()
}

/// Somewhere far away that counts what is read.
#[derive(Default)]
struct Source {
    opened: AtomicUsize,
    closed: AtomicUsize,
    read: AtomicU64,
}

struct Stream {
    source: Arc<Source>,
    at: u64,
    size: u64,
}

impl Read for Stream {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        // Servers do not always give as much as they could.
        let len = (self.size - self.at).min(block.len() as u64).min(50_000) as usize;
        for (at, place) in (self.at..).zip(&mut block[..len]) {
            *place = byte(at);
        }
        self.at += len as u64;
        self.source.read.fetch_add(len as u64, SeqCst);
        Ok(len)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.source.closed.fetch_add(1, SeqCst);
    }
}

fn start() -> Service {
    Service::start(|| {}).unwrap()
}

/// Offers a file with the contents above.
fn offer(service: &Service, name: &str, size: u64) -> (Offered, Arc<Source>) {
    let source = Arc::<Source>::default();
    let inside = source.clone();
    let open = move |at| -> Result<ReadStream> {
        inside.opened.fetch_add(1, SeqCst);
        let source = inside.clone();
        Ok(Box::new(Stream { source, at, size }))
    };
    (service.offer(name, size, Box::new(open)).unwrap(), source)
}

/// The path and everything after it.
fn path(offered: &Offered) -> &str {
    let (_, rest) = offered.address().split_once("//").unwrap();
    &rest[rest.find('/').unwrap()..]
}

fn connect(service: &Service) -> TcpStream {
    let stream = TcpStream::connect(("127.0.0.1", service.port())).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

#[derive(Debug)]
struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }
}

/// Reads the lines before the contents.
fn head(stream: &mut TcpStream) -> Answer {
    let mut text = Vec::new();
    let mut byte = [0];
    while !text.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        text.push(byte[0]);
    }
    let text = String::from_utf8(text).unwrap();
    let mut lines = text.trim_end().split("\r\n");
    let status = lines.next().unwrap().split(' ').nth(1).unwrap();
    let headers = lines.map(|line| line.split_once(": ").unwrap());
    Answer {
        status: status.parse().unwrap(),
        headers: headers
            .map(|(name, value)| (name.to_lowercase(), value.to_owned()))
            .collect(),
        body: Vec::new(),
    }
}

fn ask(service: &Service, request: &str) -> Answer {
    let mut stream = connect(service);
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = head(&mut stream);
    stream.read_to_end(&mut answer.body).unwrap();
    answer
}

fn get(service: &Service, offered: &Offered, more: &str) -> Answer {
    let (path, port) = (path(offered), service.port());
    ask(
        service,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}\r\n"),
    )
}

fn wait(what: &str, mut is_there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_there() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} never came"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn parts_are_understood() {
    use Part::{Beyond, Whole};
    let to = |range: Range<u64>| Part::Range(range);
    const LARGE: u64 = 5 << 30;
    for (wish, size, found) in [
        ("bytes=0-", 10, to(0..10)),
        ("bytes=9-", 10, to(9..10)),
        ("bytes=10-", 10, Beyond),
        ("bytes=0-0", 10, to(0..1)),
        ("bytes=2-4", 10, to(2..5)),
        ("bytes=2-400", 10, to(2..10)),
        ("bytes=10-12", 10, Beyond),
        ("bytes=-3", 10, to(7..10)),
        ("bytes=-30", 10, to(0..10)),
        ("bytes=-0", 10, Beyond),
        ("bytes=0-", 0, Beyond),
        ("bytes=-5", 0, Beyond),
        (
            "bytes=4294967296-4294967299",
            LARGE,
            to(1 << 32..(1 << 32) + 4),
        ),
        ("bytes=5368709119-", LARGE, to(LARGE - 1..LARGE)),
        ("bytes=99999999999999999999-", 10, Beyond),
        ("bytes=3-99999999999999999999", 10, to(3..10)),
        // No wish, or none that this understands
        ("bytes=4-2", 10, Whole),
        ("bytes=0-1,4-5", 10, Whole),
        ("bytes=", 10, Whole),
        ("bytes=-", 10, Whole),
        ("bytes=a-b", 10, Whole),
        ("bytes=+1-", 10, Whole),
        ("lines=0-5", 10, Whole),
        ("", 10, Whole),
    ] {
        assert_eq!(part(Some(wish), size), found, "{wish} of {size}");
    }
    assert_eq!(part(None, 10), Whole);
}

#[test]
fn films_are_given_in_parts() {
    let service = start();
    let (film, source) = offer(&service, "film.MP4", 300_000);
    assert_eq!((film.is_asked(), film.readers()), (false, 0));
    assert_eq!(source.opened.load(SeqCst), 0, "nobody has asked yet");

    let all = get(&service, &film, "");
    assert_eq!(all.status, 200);
    assert_eq!(all.header("content-length"), "300000");
    assert_eq!(all.header("accept-ranges"), "bytes");
    assert_eq!(all.header("content-type"), "video/mp4");
    assert_eq!(all.header("cache-control"), "no-store");
    assert!(all.body == bytes(0..300_000));
    assert!(film.is_asked());

    for (wish, range) in [
        ("0-", 0..300_000),
        ("1000-1003", 1000..1004),
        ("299990-", 299_990..300_000),
        ("-7", 299_993..300_000),
    ] {
        let part = get(&service, &film, &format!("Range: bytes={wish}\r\n"));
        assert_eq!(part.status, 206, "{wish}");
        let shown = format!("bytes {}-{}/300000", range.start, range.end - 1);
        assert_eq!(part.header("content-range"), shown);
        let len = (range.end - range.start).to_string();
        assert_eq!(part.header("content-length"), len);
        assert!(part.body == bytes(range), "{wish}");
    }
    let beyond = get(&service, &film, "Range: bytes=300000-\r\n");
    assert_eq!((beyond.status, beyond.body.len()), (416, 0));
    assert_eq!(beyond.header("content-range"), "bytes */300000");
    // Whoever has a part of a certain version would get the rest of it, but none is known.
    let other = get(&service, &film, "If-Range: \"1\"\r\nRange: bytes=5-\r\n");
    assert_eq!((other.status, other.body.len()), (200, 300_000));

    let opened = source.opened.load(SeqCst);
    let (path, port) = (path(&film), service.port());
    let host = format!("Host: localhost:{port}\r\n");
    let about = ask(
        &service,
        &format!("HEAD {path} HTTP/1.1\r\n{host}Range: bytes=2-3\r\n\r\n"),
    );
    assert_eq!((about.status, about.header("content-length")), (206, "2"));
    assert!(about.body.is_empty());
    assert_eq!(
        source.opened.load(SeqCst),
        opened,
        "nothing is read for that"
    );
}

#[test]
fn empty_and_very_large_files_are_given() {
    let service = start();
    let (empty, _) = offer(&service, "nothing.mp3", 0);
    let answer = get(&service, &empty, "");
    assert_eq!((answer.status, answer.header("content-length")), (200, "0"));
    assert_eq!(get(&service, &empty, "Range: bytes=0-\r\n").status, 416);

    const SIZE: u64 = (5 << 30) + 123;
    let (large, _) = offer(&service, "large.mkv", SIZE);
    for (wish, range) in [
        ("4294967290-4294967300", 4_294_967_290..4_294_967_301),
        ("-1000", SIZE - 1000..SIZE),
    ] {
        let part = get(&service, &large, &format!("Range: bytes={wish}\r\n"));
        assert!(part.body == bytes(range), "{wish}");
    }
}

#[test]
fn names_are_part_of_the_address() {
    let service = start();
    for (name, written) in [
        ("film.mp4", "film.mp4"),
        ("a b#c?d%.mkv", "a%20b%23c%3Fd%25.mkv"),
        (
            "影片 第1集.mp4",
            "%E5%BD%B1%E7%89%87%20%E7%AC%AC1%E9%9B%86.mp4",
        ),
        ("Жизнь.avi", "%D0%96%D0%B8%D0%B7%D0%BD%D1%8C.avi"),
        ("a/b\\c\".mp3", "a%2Fb%5Cc%22.mp3"),
    ] {
        let (offered, _) = offer(&service, name, 10);
        let address = offered.address();
        let start = format!("http://127.0.0.1:{}/", service.port());
        let (key, last) = address
            .strip_prefix(&start)
            .unwrap()
            .split_once('/')
            .unwrap();
        assert_eq!((key.len(), last), (43, written));
        assert!(address.is_ascii() && !address.contains(' '));
        assert_eq!(get(&service, &offered, "").body, bytes(0..10), "{name}");
    }
    let [(first, _), (second, _)] = [(); 2].map(|()| offer(&service, "same.mp4", 1));
    assert_ne!(first.address(), second.address());
}

#[test]
fn whoever_does_not_know_the_address_gets_nothing() {
    let service = start();
    let (film, source) = offer(&service, "film.mp4", 1000);
    let (path, port) = (path(&film), service.port());
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let wrong = path[1..44].chars().rev().collect::<String>();
    for (request, status) in [
        (format!("GET / HTTP/1.1\r\n{host}\r\n"), 404),
        (format!("GET /film.mp4 HTTP/1.1\r\n{host}\r\n"), 404),
        (format!("GET /{wrong}/film.mp4 HTTP/1.1\r\n{host}\r\n"), 404),
        (
            format!("GET {}/film.mp4 HTTP/1.1\r\n{host}\r\n", &path[..43]),
            404,
        ),
        (format!("GET ../../etc/passwd HTTP/1.1\r\n{host}\r\n"), 404),
        // A page on the web would have its own name there.
        (
            format!("GET {path} HTTP/1.1\r\nHost: page.example:{port}\r\n\r\n"),
            403,
        ),
        (
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
            403,
        ),
        (format!("GET {path} HTTP/1.1\r\n\r\n"), 403),
        (
            format!("PUT {path} HTTP/1.1\r\n{host}Content-Length: 0\r\n\r\n"),
            405,
        ),
        (format!("DELETE {path} HTTP/1.1\r\n{host}\r\n"), 405),
    ] {
        let answer = ask(&service, &request);
        assert_eq!((answer.status, answer.body.len()), (status, 0), "{request}");
    }
    assert!(!film.is_asked() && source.opened.load(SeqCst) == 0);
    // The name is only there for people.
    let answer = ask(
        &service,
        &format!("GET {}/x?y=1 HTTP/1.1\r\n{host}\r\n", &path[..44]),
    );
    assert_eq!(answer.status, 200);
}

#[test]
fn a_slow_player_does_not_fill_the_memory() {
    let service = start();
    let (film, source) = offer(&service, "film.mkv", 1 << 30);
    let mut player = connect(&service);
    let port = service.port();
    write!(
        player,
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n",
        path(&film)
    )
    .unwrap();
    assert_eq!(head(&mut player).status, 200);
    // It pauses. The system keeps some of the film on the way.
    let mut before = u64::MAX;
    wait("the end of reading", || {
        thread::sleep(Duration::from_millis(100));
        let now = source.read.load(SeqCst);
        std::mem::replace(&mut before, now) == now
    });
    assert!(before < 32 << 20, "{before} bytes");
    assert_eq!(film.readers(), 1);
    // Then it goes on.
    let mut part = vec![0; 40 << 20];
    player.read_exact(&mut part).unwrap();
    assert!(part == bytes(0..40 << 20));

    // It goes to another place, and closes the connection for that.
    drop(player);
    wait("the end of reading", || source.closed.load(SeqCst) == 1);
    let read = source.read.load(SeqCst);
    assert_eq!(film.readers(), 0);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(source.read.load(SeqCst), read, "nobody reads anymore");
    assert!(film.take_failure().is_none(), "that is not a failure");
}

#[test]
fn ten_connections_read_at_the_same_time() {
    let service = start();
    let (film, source) = offer(&service, "film.mkv", 1 << 30);
    thread::scope(|scope| {
        for n in 0..10 {
            let (service, film) = (&service, &film);
            scope.spawn(move || {
                let from = n * 99_999_999;
                let to = from + 3_000_000;
                let part = get(
                    service,
                    film,
                    &format!("Range: bytes={from}-{}\r\n", to - 1),
                );
                assert!(part.body == bytes(from..to), "{n}");
            });
        }
    });
    assert_eq!(source.opened.load(SeqCst), 10);

    // There is a limit, for programs that forget to close them.
    let host = format!("Host: 127.0.0.1:{}\r\n", service.port());
    let mut players: Vec<_> = (0..MAX_VISITORS).map(|_| connect(&service)).collect();
    for player in &mut players {
        write!(player, "GET {} HTTP/1.1\r\n{host}\r\n", path(&film)).unwrap();
        assert_eq!(head(player).status, 200);
    }
    assert_eq!(film.readers(), MAX_VISITORS);
    assert_eq!(get(&service, &film, "").status, 503);
    players.pop();
    wait("room for one more", || film.readers() < MAX_VISITORS);
    wait("room for one more", || {
        get(&service, &film, "Range: bytes=0-9\r\n").status == 206
    });
}

#[test]
fn nobody_reads_what_is_not_offered_anymore() {
    let service = start();
    let (film, source) = offer(&service, "film.mkv", 1 << 30);
    let host = format!("Host: 127.0.0.1:{}\r\n", service.port());
    let request = format!("GET {} HTTP/1.1\r\n{host}\r\n", path(&film));
    let mut player = connect(&service);
    player.write_all(request.as_bytes()).unwrap();
    assert_eq!(head(&mut player).status, 200);
    drop(film);
    // The player gets what is on the way, and then the connection ends.
    let mut rest = Vec::new();
    let _ = player.read_to_end(&mut rest);
    assert!(rest.len() < 32 << 20);
    wait("the end of reading", || source.closed.load(SeqCst) == 1);
    assert_eq!(ask(&service, &request).status, 404);

    // The same happens with everything when the service ends, and the door closes.
    let (film, source) = offer(&service, "film.mkv", 1 << 30);
    let mut player = connect(&service);
    write!(player, "GET {} HTTP/1.1\r\n{host}\r\n", path(&film)).unwrap();
    assert_eq!(head(&mut player).status, 200);
    let port = service.port();
    drop(service);
    wait("the end of reading", || source.closed.load(SeqCst) == 1);
    wait("a closed door", || {
        TcpStream::connect(("127.0.0.1", port)).is_err()
    });
}

#[test]
fn failures_are_told() {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let service = Service::start(move || {
        counted.fetch_add(1, SeqCst);
    });
    let service = service.unwrap();
    let broken = service.offer(
        "film.mp4",
        100,
        Box::new(|_| Err(VfsError::other("no way"))),
    );
    let broken = broken.unwrap();
    let answer = get(&service, &broken, "");
    assert_eq!((answer.status, answer.body.len()), (502, 0));
    wait("a message", || count.load(SeqCst) >= 2);
    assert_eq!(broken.take_failure().unwrap().message, "no way");
    assert!(broken.take_failure().is_none(), "only once");

    /// Ends too early, with or without a reason.
    struct Short(usize, bool);
    impl Read for Short {
        fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
            let len = self.0.min(block.len());
            self.0 -= len;
            match (len, self.1) {
                (0, true) => Err(io::ErrorKind::ConnectionReset.into()),
                _ => Ok(len),
            }
        }
    }
    for has_reason in [false, true] {
        let open = move |_| -> Result<ReadStream> { Ok(Box::new(Short(70, has_reason))) };
        let short = service.offer("film.mp4", 100, Box::new(open)).unwrap();
        let answer = get(&service, &short, "");
        // The player can see that something is missing.
        assert_eq!(
            (answer.header("content-length"), answer.body.len()),
            ("100", 70)
        );
        wait("the end", || short.readers() == 0);
        assert_eq!(short.take_failure().is_some(), has_reason);
    }
}

/// Every user can see the command line of a player in most Linux systems.
#[test]
#[cfg(target_os = "linux")]
fn other_users_get_nothing() {
    use std::{os::unix::process::CommandExt, process::Command};
    let service = start();
    let (film, source) = offer(&service, "film.mp4", 1000);
    let (path, port) = (path(&film), service.port());
    let script = format!(
        "exec 3<>/dev/tcp/127.0.0.1/{port}; \
         printf 'GET {path} HTTP/1.1\\r\\nHost: 127.0.0.1:{port}\\r\\n\\r\\n' >&3; head -1 <&3"
    );
    let ask = |user: Option<u32>| {
        let mut bash = Command::new("bash");
        bash.args(["-c", &script]).current_dir("/");
        if let Some(user) = user {
            bash.uid(user).gid(user);
        }
        let answer = bash.output().ok()?;
        Some(String::from_utf8_lossy(&answer.stdout).into_owned())
    };
    let Some(own) = ask(None) else {
        println!("There is no bash here.");
        return;
    };
    assert!(own.contains(" 200 "), "{own}");
    let opened = source.opened.load(SeqCst);
    // Only root may become somebody else.
    let Some(other) = ask(Some(65_534)) else {
        println!("This user cannot become another one.");
        return;
    };
    assert!(other.contains(" 403 "), "{other}");
    assert_eq!(source.opened.load(SeqCst), opened);
}
