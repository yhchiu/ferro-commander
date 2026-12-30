//! Reads archives with the plugin as the program does.

mod common;

use common::{RawFile, RawZip, plugin};
use ferro_plugin::{Answer, FileRequest, Nobody, Question, User, host::OpenedFile, keys};
use ferro_vfs::*;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
};
use tar::{Builder, EntryType, Header};

const ENDINGS: [&str; 8] = [
    "zip", "7z", "tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst", "tar.lz",
];
const TIME: u64 = 1_234_567_890;

struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// Writes a file and returns what opens it.
    fn file(&self, name: &str, data: &[u8]) -> FileRequest {
        std::fs::write(self.0.path().join(name), data).unwrap();
        FileRequest::new(LocalFs::from_native(self.0.path()).child(name))
    }

    fn open(&self, name: &str, data: &[u8]) -> Result<OpenedFile> {
        open(self.file(name, data), &Nobody)
    }
}

fn open(request: FileRequest, user: &dyn User) -> Result<OpenedFile> {
    OpenedFile::open(plugin(), request, Arc::new(LocalFs), user)
}

fn read(fs: &dyn Vfs, path: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut stream = fs.open_read(&VPath::new(path), 0)?;
    stream.read_to_end(&mut data)?;
    Ok(data)
}

fn names(fs: &dyn Vfs, folder: &str) -> Vec<String> {
    let entries = fs.list(&VPath::new(folder)).unwrap();
    entries.into_iter().map(|entry| entry.name).collect()
}

fn kind<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("the operation should have failed").kind
}

/// Compresses like the ending says.
fn compress(ending: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    match ending {
        "gz" => {
            let mut gz = flate2::write::GzEncoder::new(&mut out, flate2::Compression::fast());
            gz.write_all(data).unwrap();
            gz.finish().unwrap();
        }
        "bz2" => {
            let mut bz = bzip2::write::BzEncoder::new(&mut out, bzip2::Compression::fast());
            bz.write_all(data).unwrap();
            bz.finish().unwrap();
        }
        "xz" => {
            let options = lzma_rust2::XzOptions::with_preset(1);
            let mut xz = lzma_rust2::XzWriter::new(&mut out, options).unwrap();
            xz.write_all(data).unwrap();
            xz.finish().unwrap();
        }
        "lz" => {
            let options = lzma_rust2::LzipOptions::with_preset(1);
            let mut lz = lzma_rust2::LzipWriter::new(&mut out, options);
            lz.write_all(data).unwrap();
            lz.finish().unwrap();
        }
        "zst" => zstd::stream::copy_encode(data, &mut out, 1).unwrap(),
        _ => out.extend(data),
    }
    out
}

fn header(kind: EntryType, size: usize) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(size as u64);
    header.set_mode(0o640);
    header.set_mtime(TIME);
    header.set_uid(1000);
    header.set_gid(100);
    header
}

fn sample_tar() -> Vec<u8> {
    let mut tar = Builder::new(Vec::new());
    for (path, data) in conformance::sample() {
        let data = data.as_ref();
        let kind = data.map_or(EntryType::Directory, |_| EntryType::Regular);
        let data = data.map(Vec::as_slice).unwrap_or_default();
        let mut header = header(kind, data.len());
        tar.append_data(&mut header, path, data).unwrap();
    }
    tar.into_inner().unwrap()
}

fn sample_zip(method: zip::CompressionMethod, password: Option<&str>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2009, 2, 13, 23, 31, 30).unwrap();
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(time);
    for (path, data) in conformance::sample() {
        match (data, password) {
            (None, _) => zip.add_directory(path, options).unwrap(),
            (Some(data), None) => {
                zip.start_file(path, options).unwrap();
                zip.write_all(&data).unwrap();
            }
            (Some(data), Some(password)) => {
                let options = options.with_aes_encryption(zip::AesMode::Aes256, password);
                zip.start_file(path, options).unwrap();
                zip.write_all(&data).unwrap();
            }
        }
    }
    zip.finish().unwrap().into_inner()
}

/// Puts all files into one block each, or into a single one.
fn sample_7z(is_solid: bool, password: Option<&str>, has_hidden_names: bool) -> Vec<u8> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    let mut writer = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
    let mut methods = vec![Lzma2Options::from_level(1).into()];
    if let Some(password) = password {
        methods.insert(0, AesEncoderOptions::new(password.into()).into());
    }
    writer.set_content_methods(methods);
    writer.set_encrypt_header(has_hidden_names);
    let (mut entries, mut data) = (Vec::new(), Vec::new());
    for (path, contents) in conformance::sample() {
        let mut entry = match contents {
            Some(_) => ArchiveEntry::new_file(path),
            None => ArchiveEntry::new_directory(path),
        };
        entry.has_last_modified_date = true;
        entry.last_modified_date = ((TIME + 11_644_473_600) * 10_000_000).into();
        entry.has_creation_date = true;
        entry.creation_date = ((TIME + 11_644_473_600 - 60) * 10_000_000).into();
        entry.has_windows_attributes = true;
        entry.windows_attributes = 0o640 << 16 | 0x8000;
        match contents.filter(|contents| !contents.is_empty()) {
            Some(contents) if is_solid => {
                entries.push(entry);
                data.push(SourceReader::new(std::io::Cursor::new(contents)));
            }
            contents => {
                let contents = contents.map(std::io::Cursor::new);
                writer.push_archive_entry(entry, contents).unwrap();
            }
        }
    }
    if is_solid {
        writer.push_archive_entries(entries, data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn every_type_keeps_the_promises_of_the_trait() {
    let place = Place::new();
    let tar = sample_tar();
    std::thread::scope(|scope| {
        for ending in ENDINGS {
            let (place, tar) = (&place, &tar);
            scope.spawn(move || {
                let name = format!("sample.{ending}");
                let data = match ending.strip_prefix("tar.") {
                    _ if ending == "zip" => sample_zip(zip::CompressionMethod::Deflated, None),
                    _ if ending == "7z" => sample_7z(true, None, false),
                    None => tar.clone(),
                    Some(ending) => compress(ending, tar),
                };
                let fs = place.open(&name, &data).unwrap();
                conformance::check_reading(&fs, &VPath::root());
                assert_eq!(fs.origin().unwrap().1.name(), Some(&*name));
                let entry = fs.stat(&VPath::new("block")).unwrap();
                if ending == "zip" {
                    // The archive says nothing about the time zone.
                    let distance = entry.modified.unwrap().abs_diff(TIME as i64 * 1000);
                    assert!(distance <= 14 * 3_600_000, "{distance}");
                } else {
                    let expected = (Some(TIME as i64 * 1000), Some(0o640));
                    assert_eq!((entry.modified, entry.mode), expected);
                }
                let created = (ending == "7z").then_some((TIME as i64 - 60) * 1000);
                assert_eq!((entry.created, entry.accessed), (created, None));
                let owner = ending.starts_with("tar").then_some("1000");
                assert_eq!(entry.owner.as_deref(), owner, "{ending}");
                // Those of Unix have permissions instead.
                assert_eq!(entry.attributes, None);
            });
        }
    });
}

#[test]
fn details_in_the_list_of_a_zip_archive_are_read() {
    /// All three times as Windows writes them, a second apart.
    fn times() -> Vec<u8> {
        let mut extra = vec![0, 0, 0, 0, 1, 0, 24, 0];
        for later in 0..3 {
            let time = (TIME + later + 11_644_473_600) * 10_000_000;
            extra.extend(time.to_le_bytes());
        }
        extra
    }
    let add = |system, number, extra: &[u8]| {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut options = zip::write::SimpleFileOptions::default()
            .system(system)
            .into_full_options();
        options.add_extra_field(number, extra, true).unwrap();
        zip.start_file("a", options).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let place = Place::new();
    let stat = |data: &[u8]| {
        let fs = place.open("a.zip", data).unwrap();
        fs.stat(&VPath::new("a")).unwrap()
    };

    let mut data = add(zip::System::Dos, 0x000A, &times());
    // The attributes are 38 bytes after the beginning of the record.
    let record = data.windows(4).rposition(|bytes| bytes == b"PK\x01\x02");
    let record = record.unwrap();
    data[record + 38..record + 42].copy_from_slice(&0x23_u32.to_le_bytes());
    let entry = stat(&data);
    let time = TIME as i64 * 1000;
    assert_eq!(entry.modified, Some(time));
    assert_eq!(entry.accessed, Some(time + 1000));
    assert_eq!(entry.created, Some(time + 2000));
    assert_eq!((entry.attributes, entry.mode), (Some(0x23), None));
    assert!(entry.hidden && entry.readonly);
    assert_eq!((entry.owner, entry.group), (None, None));

    // The library refuses to write owners, so another number is replaced by theirs.
    let owned = |owners: &[u8]| {
        let mut data = add(zip::System::Unix, 0x9999, owners);
        let number = data.windows(2).rposition(|bytes| bytes == [0x99, 0x99]);
        let number = number.unwrap();
        data[number..number + 2].copy_from_slice(&0x7875_u16.to_le_bytes());
        stat(&data)
    };
    let owners = [1, 4, 0xE8, 3, 0, 0, 2, 0x64, 0];
    let entry = owned(&owners);
    assert_eq!(entry.owner.as_deref(), Some("1000"));
    assert_eq!(entry.group.as_deref(), Some("100"));
    assert_eq!((entry.attributes, entry.created), (None, None));
    // Lengths that are not true.
    for damaged in [&owners[..3], &[1], &[1, 9], &[1, 200, 1], &[1, 1, 5, 3, 1]] {
        owned(damaged);
    }
}

#[test]
fn every_method_of_zip_is_understood() {
    use zip::CompressionMethod as Method;
    let place = Place::new();
    // LZMA and Deflate64 are missing, because they cannot be written here.
    for method in [
        Method::Stored,
        Method::Bzip2,
        Method::Zstd,
        Method::Xz,
        Method::Ppmd,
    ] {
        let fs = place.open("sample.zip", &sample_zip(method, None));
        conformance::check_reading(&fs.unwrap(), &VPath::root());
    }
}

#[test]
fn archives_tell_which_files_can_be_read_from_any_place() {
    use zip::CompressionMethod as Method;
    let place = Place::new();
    let tar = sample_tar();
    let packed = compress("gz", &tar);
    let archives = [
        ("stored.zip", sample_zip(Method::Stored, None), true),
        ("packed.zip", sample_zip(Method::Deflated, None), false),
        (
            "secret.zip",
            sample_zip(Method::Stored, Some("geheim")),
            false,
        ),
        ("plain.tar", tar, true),
        ("packed.tar.gz", packed, false),
        ("sample.7z", sample_7z(true, None, false), false),
    ];
    for (name, data, is_stored) in archives {
        let fs = open(place.file(name, &data), &Typist::new(&["geheim"])).unwrap();
        let mut found = fs.list(&VPath::root()).unwrap();
        found.retain(|entry| entry.stored);
        let is_right = found.iter().all(|entry| entry.kind == Kind::File);
        assert!(
            is_right && found.is_empty() != is_stored,
            "{name}: {found:?}"
        );
    }
}

/// Answers with one password after the other.
#[derive(Default)]
struct Typist {
    passwords: Mutex<Vec<&'static str>>,
    questions: Mutex<Vec<Question>>,
}

impl Typist {
    fn new(passwords: &[&'static str]) -> Self {
        Self {
            passwords: Mutex::new(passwords.iter().rev().copied().collect()),
            ..Self::default()
        }
    }

    /// The texts of all questions so far.
    fn asked(&self) -> Vec<String> {
        let questions = std::mem::take(&mut *self.questions.lock().unwrap());
        let texts = questions.into_iter();
        texts
            .map(|question| question.text.get("en").to_owned())
            .collect()
    }
}

impl User for Typist {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.questions.lock().unwrap().push(question.clone());
        let mut answer = Answer::default();
        if !question.fields.is_empty() {
            let password = self.passwords.lock().unwrap().pop();
            let password = password.ok_or(ErrorKind::Cancelled)?;
            answer.values.insert(keys::PASSWORD.into(), password.into());
        }
        Ok(answer)
    }
}

#[test]
fn encrypted_files_need_the_password() {
    let place = Place::new();
    let zip = sample_zip(zip::CompressionMethod::Deflated, Some("正確"));
    let request = place.file("sample.zip", &zip);

    let user = Typist::new(&["wrong", "正確"]);
    let fs = open(request.clone(), &user).unwrap();
    conformance::check_reading(&fs, &VPath::root());
    let asked = user.asked();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].contains("Without") && asked[1].contains("not the right"));

    // Whoever knows the answers is not asked.
    let mut known = request.clone();
    known.values = fs.values();
    let fs = open(known, &user).unwrap();
    assert_eq!(read(&fs, "/block").unwrap().len(), 512);
    assert!(user.asked().is_empty());

    let fs = open(request.clone(), &Typist::new(&[""])).unwrap();
    assert_eq!(names(&fs, "/folder").len(), 3);
    assert_eq!(kind(read(&fs, "/block")), ErrorKind::AuthFailed);

    let cancelled = open(request.clone(), &Typist::new(&["wrong"]));
    assert_eq!(kind(cancelled), ErrorKind::Cancelled);
}

#[test]
fn encrypted_7z_archives_need_the_password() {
    let place = Place::new();
    let request = place.file("sample.7z", &sample_7z(true, Some("正確"), false));
    let user = Typist::new(&["wrong", "正確"]);
    let fs = open(request.clone(), &user).unwrap();
    conformance::check_reading(&fs, &VPath::root());
    assert_eq!(user.asked().len(), 2);
    let fs = open(request, &Typist::new(&[""])).unwrap();
    assert_eq!(names(&fs, "/folder").len(), 3);
    assert_eq!(kind(read(&fs, "/block")), ErrorKind::AuthFailed);

    // Nothing can be seen if the names are encrypted.
    let request = place.file("hidden.7z", &sample_7z(false, Some("正確"), true));
    let user = Typist::new(&["", "wrong", "正確"]);
    let fs = open(request.clone(), &user).unwrap();
    conformance::check_reading(&fs, &VPath::root());
    let asked = user.asked();
    assert_eq!(asked.len(), 3);
    assert!(asked[0].contains("names") && asked[1].contains("names"));
    assert!(asked[2].contains("not the right"), "{asked:?}");
    assert_eq!(kind(open(request, &Nobody)), ErrorKind::Cancelled);
}

#[test]
fn archives_can_be_split_into_several_files() {
    let place = Place::new();
    for (name, data) in [
        ("sample.7z", sample_7z(true, None, false)),
        (
            "sample.zip",
            sample_zip(zip::CompressionMethod::Stored, None),
        ),
    ] {
        let size = data.len().div_ceil(4);
        for (index, part) in data.chunks(size).enumerate() {
            place.file(&format!("{name}.{:03}", index + 1), part);
        }
        let first = format!("{name}.001");
        let fs = place.open(&first, &data[..size]).unwrap();
        conformance::check_reading(&fs, &VPath::root());
        // Windows would only remove it once nobody uses it anymore.
        drop(fs);
        std::fs::remove_file(place.0.path().join(format!("{name}.004"))).unwrap();
        let error = place.open(&first, &data[..size]).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Damaged, "{error}");
    }
}

#[test]
fn programs_that_unpack_themselves_are_archives() {
    let place = Place::new();
    let zip = sample_zip(zip::CompressionMethod::Deflated, None);
    let program = [b"MZ some program".as_slice(), &zip].concat();
    let fs = place.open("setup.exe", &program).unwrap();
    conformance::check_reading(&fs, &VPath::root());
    let other = place.open("other.exe", b"MZ some program");
    assert_eq!(kind(other), ErrorKind::Unsupported);
}

#[test]
fn a_compressed_file_is_shown_as_an_archive() {
    let place = Place::new();
    let text = b"line\n".repeat(100_000);
    for ending in ["gz", "bz2", "xz", "zst", "lz"] {
        let name = format!("notes.txt.{ending}");
        let fs = place.open(&name, &compress(ending, &text)).unwrap();
        assert_eq!(names(&fs, "/"), ["notes.txt"]);
        let entry = fs.stat(&VPath::new("/notes.txt")).unwrap();
        assert_eq!(entry.size, 500_000);
        assert!(entry.modified.is_some(), "the time of the file itself");
        assert!(read(&fs, "/notes.txt").unwrap() == text);
    }
    // Two of them behind each other are one file.
    let twice = [compress("gz", b"one "), compress("gz", b"two")].concat();
    let fs = place.open("both.gz", &twice).unwrap();
    assert_eq!(read(&fs, "/both").unwrap(), b"one two");
}

#[test]
fn old_names_are_shown_in_the_right_encoding() {
    let place = Place::new();
    let encode = |text: &'static str| encoding_rs::BIG5.encode(text).0;
    // The second byte of 許, 功 and 蓋 is a backslash.
    let file = encode("報告/許功蓋.txt");
    let folder = encode("照片與文件/");
    let zip = RawZip::default().store(&file).store(&folder).finish();
    let request = place.file("big5.zip", &zip);
    let in_language = |language: &str| FileRequest {
        language: language.into(),
        ..request.clone()
    };
    let fs = open(in_language("zh-TW"), &Nobody).unwrap();
    assert_eq!(names(&fs, "/"), ["報告", "照片與文件"]);
    assert_eq!(names(&fs, "/報告"), ["許功蓋.txt"]);
    assert!(read(&fs, "/報告/許功蓋.txt").unwrap().is_empty());

    let gbk = encoding_rs::GBK.encode("新建文件夹/说明.txt").0;
    let zip = RawZip::default().store(&gbk).finish();
    let mut request = place.file("gbk.zip", &zip);
    request.values.insert("names".into(), "gbk".into());
    let fs = open(request, &Nobody).unwrap();
    assert_eq!(names(&fs, "/新建文件夹"), ["说明.txt"]);

    let mut tar = Builder::new(Vec::new());
    let mut header = header(EntryType::Regular, 2);
    header.as_old_mut().name[..file.len()].copy_from_slice(&file);
    header.set_cksum();
    tar.append(&header, &b"ok"[..]).unwrap();
    let mut request = place.file("big5.tar", &tar.into_inner().unwrap());
    request.language = "zh-TW".into();
    let fs = open(request, &Nobody).unwrap();
    assert_eq!(read(&fs, "/報告/許功蓋.txt").unwrap(), b"ok");
}

#[test]
fn nothing_gets_out_of_an_archive() {
    let place = Place::new();
    let zip = RawZip::default()
        .store(b"../../up.txt")
        .store(b"/etc/passwd")
        .store(b"..\\..\\dos.txt")
        .store(b"C:\\Windows\\system.ini")
        .store(b"a/\0b");
    let fs = place.open("evil.zip", &zip.finish()).unwrap();
    assert_eq!(names(&fs, "/"), ["up.txt", "etc", "dos.txt", "C:", "a"]);
    assert_eq!(names(&fs, "/a"), ["b"]);

    let mut tar = Builder::new(Vec::new());
    for (path, kind, target) in [
        ("../../up.txt", EntryType::Regular, ""),
        ("/etc/passwd", EntryType::Regular, ""),
        ("link", EntryType::Symlink, "../../../../etc/passwd"),
        ("root", EntryType::Symlink, "/etc"),
        ("same", EntryType::Link, "/../../etc/shadow"),
        ("disk", EntryType::Block, ""),
    ] {
        let mut header = header(kind, 0);
        let name = &mut header.as_old_mut().name;
        name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_link_name_literal(target).unwrap();
        header.set_cksum();
        tar.append(&header, &b""[..]).unwrap();
    }
    let data = tar.into_inner().unwrap();
    let fs = place.open("evil.tar", &data).unwrap();
    let all = ["up.txt", "etc", "link", "root", "same", "disk"];
    assert_eq!(names(&fs, "/"), all);
    for name in &all[2..] {
        assert!(read(&fs, name).is_err(), "{name}");
        assert!(fs.list(&VPath::new(name)).is_err(), "{name}");
    }
}

#[test]
fn bombs_do_no_harm() {
    let place = Place::new();
    // A file that claims to be small, but is not.
    let zeros = vec![0; 100 << 20];
    let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    deflate.write_all(&zeros).unwrap();
    let packed = deflate.finish().unwrap();
    let mut zip = RawZip::default();
    zip.add(&RawFile {
        name: b"small",
        packed: &packed,
        method: 8,
        size: 1000,
        ..RawFile::default()
    });
    let fs = place.open("bomb.zip", &zip.finish()).unwrap();
    let mut stream = fs.open_read(&VPath::new("/small"), 0).unwrap();
    let mut out = Vec::new();
    let result = stream.read_to_end(&mut out);
    assert!(result.is_err() && out.len() <= 1000, "{result:?}");

    // A name that would fill the memory.
    let mut tar = Builder::new(Vec::new());
    let mut long = header(EntryType::GNULongName, zeros.len());
    long.set_cksum();
    tar.append(&long, zeros.as_slice()).unwrap();
    let data = compress("gz", &tar.into_inner().unwrap());
    let error = place.open("bomb.tar.gz", &data).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Damaged, "{error}");

    // More folders than any system can have inside of each other.
    let mut tar = Builder::new(Vec::new());
    let mut deep = header(EntryType::Regular, 0);
    tar.append_data(&mut deep, "a/".repeat(50_000) + "b", &b""[..])
        .unwrap();
    let data = tar.into_inner().unwrap();
    assert_eq!(kind(place.open("deep.tar", &data)), ErrorKind::Unsupported);
}

#[test]
fn damaged_archives_show_what_is_left() {
    let place = Place::new();
    let tar = sample_tar();
    // The large file is near the beginning.
    let cut = &tar[..tar.len() - 600_000];
    for (name, data) in [
        ("cut.tar", cut.to_vec()),
        ("cut.tar.gz", compress("gz", cut)),
        ("changed.tar.gz", {
            let mut packed = compress("gz", &tar);
            let checksum = packed.len() - 8;
            packed[checksum] ^= 1;
            packed
        }),
        ("cut.tar.zst", {
            let mut packed = compress("zst", &tar);
            packed.truncate(packed.len() - 20);
            packed
        }),
    ] {
        let request = place.file(name, &data);
        assert_eq!(kind(open(request.clone(), &Nobody)), ErrorKind::Damaged);
        let user = Typist::default();
        let fs = open(request, &user).unwrap();
        assert_eq!(user.asked().len(), 1);
        assert_eq!(names(&fs, "/folder"), ["deep", " with  spaces", "empty"]);
        assert_eq!(read(&fs, "/folder/ with  spaces").unwrap(), b"spaces");
        let large = read(&fs, "/folder/deep/large.bin").unwrap();
        assert_eq!(large.len(), 3_000_001);
    }
    let mut zip = sample_zip(zip::CompressionMethod::Stored, None);
    zip[2000] ^= 1;
    let fs = place.open("changed.zip", &zip).unwrap();
    let error = read(&fs, "/folder/deep/large.bin").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Damaged, "the checksum is wrong");
    assert_eq!(read(&fs, "/block").unwrap().len(), 512);
    // Whoever opens a file in the middle learns that it is damaged, too.
    let mut solid = sample_7z(true, None, false);
    let middle = solid.len() / 2;
    solid[middle] ^= 1;
    let fs = place.open("changed.7z", &solid).unwrap();
    let error = read(&fs, "/folder/deep/large.bin").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Damaged, "{error}");
    let half = &solid[..solid.len() / 2];
    assert_eq!(kind(place.open("half.7z", half)), ErrorKind::Damaged);
    let half = &zip[..zip.len() / 2];
    assert_eq!(kind(place.open("half.zip", half)), ErrorKind::Damaged);
    let other = place.open("text.zip", b"this is no archive");
    assert_eq!(kind(other), ErrorKind::Unsupported);
    assert_eq!(
        kind(place.open("empty.tar.gz", b"")),
        ErrorKind::Unsupported
    );
}

/// Changes random bytes. The result may be anything except a crash or an endless loop.
#[test]
fn random_damage_does_no_harm() {
    let place = Place::new();
    let mut tar = Builder::new(Vec::new());
    for (name, size) in [("a", 10), ("folder/b", 3000), ("folder/long name", 700)] {
        let data = vec![b'x'; size];
        let mut header = header(EntryType::Regular, size);
        tar.append_data(&mut header, name, &*data).unwrap();
    }
    let mut link = header(EntryType::Symlink, 0);
    tar.append_link(&mut link, "link", "folder/b").unwrap();
    let tar = tar.into_inner().unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("folder/a", options).unwrap();
    zip.write_all(&[b'x'; 3000]).unwrap();
    let options = options.with_aes_encryption(zip::AesMode::Aes256, "secret");
    zip.start_file("b", options).unwrap();
    zip.write_all(b"encrypted").unwrap();
    let mut subjects = vec![("zip", zip.finish().unwrap().into_inner())];
    let mut sevenz = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
    for (name, size) in [("a", 10), ("folder/b", 3000)] {
        let entry = ArchiveEntry::new_file(name);
        let data = vec![b'x'; size];
        sevenz.push_archive_entry(entry, Some(&*data)).unwrap();
    }
    subjects.push(("7z", sevenz.finish().unwrap().into_inner()));
    for ending in ["tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst", "tar.lz"] {
        let method = ending.strip_prefix("tar.").unwrap_or_default();
        subjects.push((ending, compress(method, &tar)));
    }
    std::thread::scope(|scope| {
        for (ending, data) in &subjects {
            let place = &place;
            scope.spawn(move || {
                let mut state = 1u64;
                let mut random = || {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    (state >> 33) as usize
                };
                for _ in 0..150 {
                    let mut data = data.clone();
                    for _ in 0..=random() % 3 {
                        let place = random() % data.len();
                        data[place] = random() as u8;
                    }
                    let request = place.file(&format!("random.{ending}"), &data);
                    let user = Typist::new(&["secret", ""]);
                    let Ok(fs) = open(request, &user) else {
                        continue;
                    };
                    let mut folders = vec![VPath::root()];
                    while let Some(folder) = folders.pop() {
                        for entry in fs.list(&folder).unwrap() {
                            let path = folder.child(&entry.name);
                            if entry.kind == Kind::Dir {
                                folders.push(path);
                            } else if let Ok(stream) = fs.open_read(&path, 0) {
                                let _ =
                                    std::io::copy(&mut stream.take(1 << 24), &mut std::io::sink());
                            }
                        }
                    }
                }
            });
        }
    });
}
