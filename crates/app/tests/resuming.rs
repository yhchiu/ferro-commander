//! Going on after the connection to a real server broke in the middle of a copy or a film.
//! Run with `scripts/integration-tests.sh`.

#[path = "common/player.rs"]
mod player;

use ferro_core::{
    Location,
    jobs::*,
    steady::{Steady, WAITS},
};
use ferro_net::service::Service;
use ferro_plugin::{ConnectRequest, User, host::LoadedPlugin};
use ferro_vfs::*;
use player::Player;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const SIZE: usize = 48 << 20;
/// Where the connection breaks.
const CUT: u64 = 20 << 20;

/// Forwards connections to a server, and breaks all of them at once after a
/// number of bytes.
#[derive(Clone)]
struct Relay {
    open: Arc<Mutex<Vec<TcpStream>>>,
    left: Arc<AtomicU64>,
    forwarded: Arc<AtomicU64>,
    is_ftp: bool,
    /// How often the user is asked what to do when the connection breaks, on the way to
    /// the server and back.
    questions: [u32; 2],
}

impl Relay {
    fn new(protocol: &str) -> Self {
        Self {
            open: Arc::default(),
            left: Arc::new(u64::MAX.into()),
            forwarded: Arc::default(),
            is_ftp: protocol == "ftp",
            questions: match protocol {
                // Open files survive this without anybody noticing.
                "nfs" => [0, 0],
                // Single parts are sent again.
                "s3" => [0, 1],
                _ => [1, 1],
            },
        }
    }

    /// Returns the port that leads to `port` of the server.
    fn listen(&self, port: u16, is_control: bool) -> u16 {
        let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let own_port = listener.local_addr().unwrap().port();
        let relay = self.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                let server = TcpStream::connect((&*host, port)).unwrap();
                let clone = |stream: &TcpStream| stream.try_clone().unwrap();
                relay
                    .open
                    .lock()
                    .unwrap()
                    .extend([clone(&client), clone(&server)]);
                let (there, back) = (relay.clone(), relay.clone());
                let streams = (clone(&client), clone(&server));
                std::thread::spawn(move || there.forward(streams.0, streams.1));
                std::thread::spawn(move || {
                    if is_control {
                        back.forward_replies(server, client);
                    } else {
                        back.forward(server, client);
                    }
                });
            }
        });
        own_port
    }

    fn forward(&self, mut from: TcpStream, mut to: TcpStream) {
        let mut block = [0; 16 << 10];
        while let Ok(count @ 1..) = from.read(&mut block) {
            self.forwarded.fetch_add(count as u64, Ordering::Relaxed);
            let left = self.left.load(Ordering::Relaxed);
            if left < count as u64 {
                self.left.store(u64::MAX, Ordering::Relaxed);
                for socket in self.open.lock().unwrap().drain(..) {
                    let _ = socket.shutdown(Shutdown::Both);
                }
                return;
            }
            if left != u64::MAX {
                self.left.fetch_sub(count as u64, Ordering::Relaxed);
            }
            if to.write_all(&block[..count]).is_err() {
                return;
            }
        }
        let _ = to.shutdown(Shutdown::Write);
    }

    /// Changes the port for data in the replies of an FTP server.
    fn forward_replies(&self, from: TcpStream, mut to: TcpStream) {
        for line in BufReader::new(from).lines() {
            let Ok(mut line) = line else { break };
            if line.starts_with("227 ") {
                let start = line.find('(').unwrap() + 1;
                let numbers: Vec<u16> = line[start..line.find(')').unwrap()]
                    .split(',')
                    .map(|number| number.parse().unwrap())
                    .collect();
                let port = self.listen(numbers[4] * 256 + numbers[5], false);
                line = format!("227 Passive (127,0,0,1,{},{})", port / 256, port % 256);
            } else if line.starts_with("229 ") {
                let port = line.split('|').nth(3).unwrap().parse().unwrap();
                line = format!("229 Passive (|||{}|)", self.listen(port, false));
            }
            if to.write_all(format!("{line}\r\n").as_bytes()).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    }

    fn connect(&self, protocol: &str, port: u16) -> Arc<dyn Vfs> {
        use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
        let program = std::env::current_exe().unwrap();
        let name = format!("{DLL_PREFIX}ferro_plugin_{protocol}{DLL_SUFFIX}");
        let library = program.parent().unwrap().join(name);
        // SAFETY: the library was built from this repository.
        let plugin = unsafe { LoadedPlugin::load(&library) }.unwrap();
        let mut request = ConnectRequest::default();
        let port = self.listen(port, self.is_ftp).to_string();
        let host = match protocol {
            "webdav" => "http://127.0.0.1/dav",
            "s3" => "http://127.0.0.1",
            _ => "127.0.0.1",
        };
        for (key, value) in [
            ("host", host),
            ("port", &*port),
            ("user", "tester"),
            ("password", "not-a-secret"),
            ("security", "none"),
            ("version", "4.1"),
        ] {
            request.values.insert(key.into(), value.into());
        }
        plugin.connect(&request, &Trusting).unwrap()
    }
}

/// Trusts every server.
struct Trusting;

impl User for Trusting {
    fn ask(&self, _: &ferro_plugin::Question) -> Result<ferro_plugin::Answer> {
        Ok(ferro_plugin::Answer::default())
    }
}

/// Copies one file while the connection breaks, and tries again if there is a question.
fn copy(relay: &Relay, from: Location, to: Location, questions: u32) {
    relay.left.store(CUT, Ordering::Relaxed);
    let before = relay.forwarded.load(Ordering::Relaxed);
    let to_caps = to.fs.caps();
    let transfer = Transfer {
        from: from.fs,
        items: vec![from.path],
        to,
        new_name: None,
        options: CopyOptions::default(),
    };
    let job = Job::start(Action::Copy(transfer), &Queue::new(1), || {});
    let start = Instant::now();
    let mut errors = 0;
    loop {
        let snapshot = job.snapshot();
        if snapshot.state.is_over() {
            assert_eq!(snapshot.progress.skipped, 0);
            break;
        }
        match snapshot.question {
            Some(Question::Failed { error, done, .. }) => {
                errors += 1;
                assert_eq!(errors, 1, "{error}");
                assert_eq!(error.kind, ErrorKind::ConnectionFailed, "{error}");
                // Some of it was still on its way.
                assert!((1..2 * CUT).contains(&done), "{done} bytes");
                job.answer(Answer::Retry);
            }
            Some(question) => panic!("{question:?}"),
            None => {}
        }
        assert!(start.elapsed() < Duration::from_secs(60), "stuck");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(errors, questions);
    assert_eq!(relay.left.load(Ordering::Relaxed), u64::MAX, "it did break");
    // What was compared, and what was lost on its way, goes twice.
    let forwarded = relay.forwarded.load(Ordering::Relaxed) - before;
    let needs_everything = to_caps.has(Caps::WHOLE_FILES);
    let again = if needs_everything { CUT } else { 0 };
    let most = SIZE as u64 + again + (14 << 20);
    assert!(
        (SIZE as u64..most).contains(&forwarded),
        "{forwarded} bytes"
    );
}

/// Plays a whole film while the connection breaks. The player does not notice.
fn play(relay: &Relay, film: &Location, data: &[u8]) {
    relay.left.store(CUT, Ordering::Relaxed);
    let steady = Steady::new(film.clone(), &film.fs.stat(&film.path).unwrap(), WAITS);
    let service = Service::start(|| {}).unwrap();
    let offered = service.offer("film.mkv", SIZE as u64, Box::new(steady.opener()));
    let offered = offered.unwrap();
    let mut player = Player::start(offered.address(), 0).unwrap();
    assert_eq!(player.status, 206);
    let mut played = player.take(SIZE / 8).unwrap();
    played.extend(player.rest());
    assert!(offered.take_failure().is_none());
    assert!(played == data, "{} bytes, or other ones", played.len());
    assert_eq!(relay.left.load(Ordering::Relaxed), u64::MAX, "it did break");
}

fn check(protocol: &str, port: u16, folder: &str) {
    let relay = Relay::new(protocol);
    let fs = relay.connect(protocol, port);
    let mut state = u32::from(port);
    let data = std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    });
    let data: Vec<u8> = data.take(SIZE).collect();
    let local = tempfile::tempdir().unwrap();
    fs::write(local.path().join("film"), &data).unwrap();
    let here = |name: &str| {
        let path = LocalFs::from_native(local.path()).resolve(name);
        Location::new(Arc::new(LocalFs), path)
    };
    let folder = fs.home().resolve(folder);
    fs.create_dir(&folder).unwrap();
    copy(
        &relay,
        here("film"),
        Location::new(fs.clone(), folder.clone()),
        relay.questions[0],
    );
    let names: Vec<_> = fs.list(&folder).unwrap();
    assert_eq!(names.len(), 1, "nothing else is left: {names:?}");

    let film = folder.child("film");
    play(&relay, &Location::new(fs.clone(), film.clone()), &data);
    copy(
        &relay,
        Location::new(fs.clone(), film.clone()),
        here("back"),
        relay.questions[1],
    );
    let back = fs::read(local.path().join("back/film")).unwrap();
    assert!(back == data, "it is the same after both ways");
    fs.remove_file(&film).unwrap();
    fs.remove_dir(&folder).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn ftp_with_list() {
    check("ftp", 2121, "resuming");
}

#[test]
#[ignore = "needs servers"]
fn ftp_with_machine_listings() {
    check("ftp", 2122, "resuming");
}

#[test]
#[ignore = "needs servers"]
fn sftp() {
    check("sftp", 2242, "resuming-sftp");
}

#[test]
#[ignore = "needs servers"]
fn samba() {
    check("smb", 4455, "/files/resuming");
}

#[test]
#[ignore = "needs servers"]
fn nfs() {
    check("nfs", 20490, "/open/resuming");
}

/// Uploads have to start over, since the protocol has no way to append.
#[test]
#[ignore = "needs servers"]
fn webdav() {
    check("webdav", 8480, "/resuming");
}

#[test]
#[ignore = "needs servers"]
fn s3() {
    check("s3", 7070, "/files/resuming");
}
