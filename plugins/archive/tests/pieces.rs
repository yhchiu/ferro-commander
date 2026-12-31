//! Reads packed files in pieces and stops in the middle, as somebody does who looks at them.

mod common;

use common::{noise, plugin};
use ferro_plugin::{FileRequest, Nobody, host::OpenedFile, keys};
use ferro_vfs::*;
use std::{
    io::{self, Cursor, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use zip::{
    AesMode, CompressionMethod, ZipWriter, unstable::write::FileOptionsExt,
    write::SimpleFileOptions,
};

const MB: usize = 1 << 20;
const PIECE: usize = 64 << 10;

/// The local files, but as if they were on a server, which counts what is read.
#[derive(Default)]
struct Server {
    read: AtomicU64,
    /// Files that are open now, and the most at the same time.
    open: AtomicUsize,
    most: AtomicUsize,
    /// How many milliseconds it takes to read anything.
    delay: AtomicU64,
}

struct Counted(ReadStream, Arc<Server>);

impl Read for Counted {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(self.1.delay.load(Relaxed)));
        let count = self.0.read(data)?;
        self.1.read.fetch_add(count as u64, Relaxed);
        Ok(count)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.1.open.fetch_sub(1, Relaxed);
    }
}

struct Around(Arc<Server>);

#[rustfmt::skip]
impl Vfs for Around {
    fn label(&self) -> String { "server".into() }
    fn caps(&self) -> Caps { Caps::default() }
    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> { LocalFs.list(dir) }
    fn stat(&self, path: &VPath) -> Result<Entry> { LocalFs.stat(path) }
    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let stream = LocalFs.open_read(path, offset)?;
        let open = self.0.open.fetch_add(1, Relaxed) + 1;
        self.0.most.fetch_max(open, Relaxed);
        Ok(Box::new(Counted(stream, self.0.clone())))
    }
    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> { Err(ErrorKind::ReadOnly.into()) }
    fn create_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn remove_file(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn remove_dir(&self, _: &VPath) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> { Err(ErrorKind::ReadOnly.into()) }
}

/// An archive on a server.
struct Archive {
    fs: OpenedFile,
    server: Arc<Server>,
    _folder: tempfile::TempDir,
}

impl Archive {
    fn new(name: &str, data: &[u8]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(name), data).unwrap();
        let server = Arc::<Server>::default();
        let place = LocalFs::from_native(folder.path()).child(name);
        let password = (keys::PASSWORD.to_owned(), "geheim".to_owned());
        let request = FileRequest {
            values: [password].into(),
            ..FileRequest::new(place)
        };
        let around = Arc::new(Around(server.clone()));
        let fs = OpenedFile::open(plugin(), request, around, &Nobody).unwrap();
        Self {
            fs,
            server,
            _folder: folder,
        }
    }

    fn stream(&self, name: &str, from: usize) -> ReadStream {
        self.fs.open_read(&VPath::new(name), from as u64).unwrap()
    }

    fn piece(&self, name: &str, from: usize, length: usize) -> Vec<u8> {
        let mut data = Vec::new();
        let stream = self.stream(name, from);
        stream.take(length as u64).read_to_end(&mut data).unwrap();
        data
    }

    /// Bytes from the server since this was asked for the last time.
    fn read(&self) -> usize {
        self.server.read.swap(0, Relaxed) as usize
    }
}

fn zip(method: CompressionMethod, is_secret: bool, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(method)
        .compression_level((method == CompressionMethod::Deflated).then_some(1));
    for (name, data) in files {
        match is_secret {
            true => zip.start_file(
                *name,
                options.with_aes_encryption(AesMode::Aes256, "geheim"),
            ),
            false => zip.start_file(*name, options),
        }
        .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar(files)).unwrap();
    gz.finish().unwrap()
}

fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, name, *data).unwrap();
    }
    tar.into_inner().unwrap()
}

#[test]
fn a_packed_file_is_only_read_as_far_as_somebody_looks() {
    let (big, other) = (noise(24 * MB), noise(MB));
    let files: [(&str, &[u8]); 2] = [("/big", &big), ("/other", &other)];
    let archive = Archive::new("a.zip", &zip(CompressionMethod::Deflated, false, &files));
    archive.read();

    // The beginning, and on from there.
    for index in 0..40 {
        let from = index * PIECE;
        let piece = archive.piece("/big", from, PIECE);
        assert!(piece == big[from..from + PIECE], "{index}");
    }
    let read = archive.read();
    assert!(read < 3 * MB, "{read} of {}", 40 * PIECE);

    // The page before the end, and the end.
    for from in [22 * MB, 24 * MB - PIECE] {
        assert!(archive.piece("/big", from, PIECE) == big[from..from + PIECE]);
    }
    // Noise takes a little more when it is packed.
    let read = archive.read();
    assert!(read < 24 * MB, "{read}");

    // Something else, and back to the beginning. All of that needs one connection.
    assert!(archive.piece("/other", 9, PIECE) == other[9..9 + PIECE]);
    assert!(archive.piece("/big", 9, PIECE) == big[9..9 + PIECE]);
    let read = archive.read();
    assert!(read < MB, "{read}");
    assert_eq!(archive.server.most.load(Relaxed), 1);
}

/// Lines of a log, which get much smaller when they are packed.
fn log(len: usize) -> Vec<u8> {
    let mut log = Vec::with_capacity(len + 100);
    let mut number = 1u64;
    while log.len() < len {
        number = number.wrapping_mul(6_364_136_223_846_793_005) + 1;
        writeln!(log, "{} request {:x} took a while", log.len(), number >> 40).unwrap();
    }
    log.truncate(len);
    log
}

#[test]
fn places_in_large_files_are_remembered() {
    // Longer than what is read from a server for nothing.
    let big = log(100 * MB);
    let files: [(&str, &[u8]); 1] = [("big", &big)];
    for is_secret in [false, true] {
        let data = zip(CompressionMethod::Deflated, is_secret, &files);
        let size = data.len();
        let archive = Archive::new("a.zip", &data);
        archive.read();
        let look = |from: usize| {
            let piece = archive.piece("/big", from, PIECE);
            assert!(piece == big[from..(from + PIECE).min(big.len())], "{from}");
            archive.read()
        };
        // The beginning, the end, and pages back from there.
        assert!(look(0) < MB);
        let first = look(big.len() - PIECE);
        assert!(
            (size * 9 / 10..size + MB).contains(&first),
            "{first} of {size}"
        );
        for page in 2..40 {
            let read = look(big.len() - page * PIECE);
            assert!(read < size / 5, "page {page}: {read} of {size}");
        }
        for from in [50 * MB, 20 * MB, 99 * MB, 7 * MB, 17 * MB] {
            let read = look(from);
            assert!(read < size / 5, "{from}: {read} of {size}");
        }
        // Everything is compared with the checksum, from wherever somebody reads.
        let mut stream = archive.stream("/big", 90 * MB);
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).unwrap();
        assert!(rest == big[90 * MB..]);
        assert_eq!(archive.server.most.load(Relaxed), 1);
    }
}

#[test]
fn places_in_gzip_files_are_remembered() {
    let (small, big) = (log(300_000), log(100 * MB));
    let tar = tar_gz(&[("small", &small), ("big", &big), ("last", &small)]);
    let mut gz = Vec::new();
    for part in big.chunks(30 * MB) {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(part).unwrap();
        gz.extend(encoder.finish().unwrap());
    }
    for (name, data) in [("a.tar.gz", tar), ("big.gz", gz)] {
        let size = data.len();
        let archive = Archive::new(name, &data);
        // Opening it reads everything, and finds the places.
        let read = archive.read();
        assert!(
            (size..size + MB).contains(&read),
            "{name}: {read} of {size}"
        );
        for from in [
            100 * MB - PIECE,
            98 * MB,
            50 * MB,
            20 * MB,
            99 * MB,
            7 * MB,
            17 * MB,
        ] {
            assert!(archive.piece("/big", from, PIECE) == big[from..from + PIECE]);
            let read = archive.read();
            assert!(read < size / 5, "{name}, {from}: {read} of {size}");
        }
        // Extracting it, partly and completely, with the checksum at the end.
        for from in [90 * MB, 0] {
            let mut rest = Vec::new();
            archive.stream("/big", from).read_to_end(&mut rest).unwrap();
            assert!(rest == big[from..], "{name}");
        }
        if name == "a.tar.gz" {
            for name in ["/last", "/small"] {
                assert!(archive.piece(name, 0, MB) == small);
            }
        }
        assert_eq!(archive.server.most.load(Relaxed), 1);
    }
}

#[test]
fn damage_in_large_files_is_noticed() {
    let big = log(20 * MB);
    let files: [(&str, &[u8]); 1] = [("big", &big)];
    for is_secret in [false, true] {
        let whole = zip(CompressionMethod::Deflated, is_secret, &files);
        // The last bytes of the contents, and those of the seal of an encrypted file.
        let list = whole.windows(4).rposition(|four| four == b"PK\x01\x02");
        let end = list.unwrap() - if is_secret { 1 } else { 9 };
        let mut data = whole.clone();
        data[end] ^= 0x10;
        let archive = Archive::new("a.zip", &data);
        for from in [0, 19 * MB, 0, 19 * MB] {
            let mut stream = archive.stream("/big", from);
            let error = stream.read_to_end(&mut Vec::new()).unwrap_err();
            let error = VfsError::from(error);
            assert_eq!(error.kind, ErrorKind::Damaged, "{is_secret}, {from}");
        }
        assert!(archive.piece("/big", 18 * MB, 9) == big[18 * MB..][..9]);
    }
}

#[test]
fn the_old_encryption_only_goes_forwards() {
    let big = log(24 * MB);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_level(Some(1));
    let options = options.with_deprecated_encryption(b"geheim").unwrap();
    zip.start_file("big", options).unwrap();
    zip.write_all(&big).unwrap();
    let data = zip.finish().unwrap().into_inner();
    let archive = Archive::new("a.zip", &data);
    archive.read();
    for from in [0, PIECE, 8 * MB, 23 * MB, 23 * MB + PIECE] {
        assert!(archive.piece("/big", from, PIECE) == big[from..from + PIECE]);
    }
    // Nobody had to begin again on the way.
    let read = archive.read();
    assert!(read < data.len() + 2 * MB, "{read} of {}", data.len());
    assert!(archive.piece("/big", 5, PIECE) == big[5..5 + PIECE]);
    assert_eq!(archive.server.most.load(Relaxed), 1);
}

#[test]
fn getting_to_a_place_can_be_stopped() {
    // Smaller ones are kept in memory.
    let big = noise(34 * MB);
    let files: [(&str, &[u8]); 1] = [("big", &big)];
    let archives = [
        ("a.zip", zip(CompressionMethod::Deflated, false, &files)),
        ("s.zip", zip(CompressionMethod::Deflated, true, &files)),
        ("a.tar.zst", zstd::encode_all(&*tar(&files), 1).unwrap()),
    ];
    for (name, data) in archives {
        let archive = Archive::new(name, &data);
        archive.read();
        archive.server.delay.store(10, Relaxed);
        let mut stream = archive.stream("/big", 32 * MB);
        let mut seen = Vec::new();
        for _ in 0..3 {
            let start = Instant::now();
            let error = stream.read(&mut [0; 9]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
            assert!(start.elapsed() < Duration::from_millis(500), "{name}");
            seen.push(VfsError::progress_of(&error).unwrap());
        }
        // It goes on where it was, and says how far that is.
        assert!(seen.windows(2).all(|pair| pair[0].0 < pair[1].0), "{name}");
        let all = seen[0].1 as usize;
        assert!((32 * MB..33 * MB).contains(&all), "{name}: {all}");
        drop(stream);
        let read = archive.read();
        assert!(read < 10 * MB, "{name}: {read}");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(archive.read(), 0, "{name}: nobody waits for anything");

        // Whoever comes back soon does not begin again.
        archive.server.delay.store(0, Relaxed);
        let from = 32 * MB;
        assert!(archive.piece("/big", from, PIECE) == big[from..from + PIECE]);
        let more = archive.read();
        assert!(read + more < 34 * MB, "{name}: {read} and {more}");
    }
}

#[test]
fn every_place_is_right_in_any_order() {
    let mut big = noise(3 * MB);
    big[MB..2 * MB].fill(7);
    let other = noise(300_000);
    let files: [(&str, &[u8]); 2] = [("big", &big), ("other", &other)];
    let archives = [
        ("a.zip", zip(CompressionMethod::Deflated, false, &files)),
        ("b.zip", zip(CompressionMethod::Bzip2, false, &files)),
        ("z.zip", zip(CompressionMethod::Zstd, false, &files)),
        ("s.zip", zip(CompressionMethod::Deflated, true, &files)),
        ("t.zip", zip(CompressionMethod::Stored, true, &files)),
        ("n.zip", zip(CompressionMethod::Stored, false, &files)),
        ("a.tar.gz", tar_gz(&files)),
        ("a.tar.zst", zstd::encode_all(&*tar(&files), 1).unwrap()),
    ];
    for (name, data) in archives {
        let archive = Archive::new(name, &data);
        let mut state = 1u64;
        let mut next = |most: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as usize % most
        };
        // Some streams stay open while others begin.
        let mut open: Vec<(ReadStream, &[u8], usize)> = Vec::new();
        for _ in 0..60 {
            let (path, data) = match next(3) {
                0 => ("/other", &other),
                _ => ("/big", &big),
            };
            let from = next(data.len() + 10);
            let length = next(100_000);
            open.push((archive.stream(path, from), data, from));
            let at = next(open.len());
            let (stream, data, from) = &mut open[at];
            let mut found = Vec::new();
            let mut part = stream.by_ref().take(length as u64);
            part.read_to_end(&mut found).unwrap();
            let rest = data.get(*from..).unwrap_or_default();
            assert!(found == rest[..length.min(rest.len())], "{name} at {from}");
            *from += found.len();
            if next(2) == 0 {
                open.remove(at);
            }
        }
    }
}
