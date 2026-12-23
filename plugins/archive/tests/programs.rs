//! Reads what the usual programs write. Needs tar, zip, 7z, bsdtar, zstd and lzip.
//! Run with `scripts/integration-tests.sh`.

use ferro_plugin::{
    FileRequest, Nobody,
    host::{LoadedPlugin, OpenedFile},
    keys,
};
use ferro_vfs::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let folder = std::env::current_exe().unwrap();
    let name = format!("{DLL_PREFIX}ferro_plugin_archive{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&folder.with_file_name(name)) }.unwrap()
}

/// A folder with the sample in it, and room for archives beside it.
struct Place {
    folder: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let place = Self {
            folder: tempfile::tempdir().unwrap(),
        };
        for (path, data) in conformance::sample() {
            let path = place.sample().join(path);
            match data {
                None => std::fs::create_dir_all(path).unwrap(),
                Some(data) => std::fs::write(path, data).unwrap(),
            }
        }
        place
    }

    fn sample(&self) -> PathBuf {
        self.folder.path().join("sample")
    }

    /// Runs a program in a folder. `{}` in its arguments is the name of the archive, which
    /// is in the folder above.
    fn run(&self, folder: &Path, archive: &str, line: &str) {
        let archive = format!("../{archive}");
        let line = line.replace("{}", &archive);
        let shell = Command::new("sh")
            .args(["-c", &line])
            .current_dir(folder)
            .output();
        let output = shell.unwrap();
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{line}: {text}");
    }

    fn open(&self, archive: &str, password: &str) -> OpenedFile {
        let path = LocalFs::from_native(self.folder.path()).child(archive);
        let mut request = FileRequest::new(path);
        request
            .values
            .insert(keys::PASSWORD.into(), password.into());
        OpenedFile::open(plugin(), request, Arc::new(LocalFs), &Nobody).unwrap()
    }
}

#[test]
#[ignore = "needs programs"]
fn archives_of_the_usual_programs_can_be_read() {
    let place = Place::new();
    let lines = [
        ("gnu.tar", "tar -cf {} *"),
        ("old.tar", "tar -cf {} --format=v7 *"),
        ("ustar.tar", "tar -cf {} --format=ustar *"),
        ("pax.tar", "tar -cf {} --format=pax *"),
        ("dots.tar", "tar -cf {} ."),
        ("bsd.tar", "bsdtar -cf {} *"),
        ("gnu.tar.gz", "tar -czf {} *"),
        ("gnu.tar.bz2", "tar -cjf {} *"),
        ("gnu.tar.xz", "tar -cJf {} *"),
        (
            "threads.tar.xz",
            "tar -c * | xz -T2 --block-size=300000 > {}",
        ),
        ("gnu.tar.zst", "tar --zstd -cf {} *"),
        (
            "long.tar.zst",
            "tar -c * | zstd -q --ultra --long=27 -19 > {}",
        ),
        ("gnu.tar.lz", "tar --lzip -cf {} *"),
        ("info.zip", "zip -qr {} *"),
        ("secret.zip", "zip -qr -P secret {} *"),
        ("bsd.zip", "bsdtar --format zip -cf {} *"),
        ("deflate.zip", "7z a -tzip {} * >&2"),
        ("deflate64.zip", "7z a -tzip -mm=Deflate64 {} * >&2"),
        ("lzma.zip", "7z a -tzip -mm=LZMA {} * >&2"),
        ("ppmd.zip", "7z a -tzip -mm=PPMd {} * >&2"),
        ("bzip2.zip", "7z a -tzip -mm=BZip2 {} * >&2"),
        ("solid.7z", "7z a {} * >&2"),
        ("fast.7z", "7z a -mx=1 -ms=off {} * >&2"),
        ("copy.7z", "7z a -mx=0 {} * >&2"),
        ("ppmd.7z", "7z a -m0=PPMd {} * >&2"),
        ("bzip2.7z", "7z a -m0=BZip2 {} * >&2"),
        ("deflate.7z", "7z a -m0=Deflate {} * >&2"),
        ("lzma.7z", "7z a -m0=LZMA {} * >&2"),
        (
            "filters.7z",
            "7z a -m0=BCJ2 -m1=LZMA -m2=LZMA -m3=LZMA {} * >&2",
        ),
        ("delta.7z", "7z a -m0=Delta:4 -m1=LZMA2 {} * >&2"),
        ("secret.7z", "7z a -psecret {} * >&2"),
        ("hidden.7z", "7z a -psecret -mhe {} * >&2"),
        ("parts.7z.001", "7z a -mx=0 -v1m ../parts.7z * >&2"),
        ("aes.zip", "7z a -tzip -mem=AES256 -psecret {} * >&2"),
        (
            "aes-lzma.zip",
            "7z a -tzip -mm=LZMA -mem=AES128 -psecret {} * >&2",
        ),
    ];
    std::thread::scope(|scope| {
        for lines in lines.chunks(lines.len().div_ceil(4)) {
            let place = &place;
            scope.spawn(move || {
                for (archive, line) in lines {
                    eprintln!("{archive}");
                    place.run(&place.sample(), archive, line);
                    let fs = place.open(archive, "secret");
                    conformance::check_reading(&fs, &VPath::root());
                }
            });
        }
    });
}

#[test]
#[ignore = "needs programs"]
fn times_and_links_are_read() {
    let place = Place::new();
    let folder = place.folder.path().join("links");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("one"), "one").unwrap();
    let line = "touch -d '1965-04-03 02:01:00.5 UTC' one
        chmod 750 one; ln one two; ln -s ../one sub/up; ln -s sub folder; ln -s /etc out
        mkfifo pipe; tar -cf {} --format=pax one two sub folder out pipe";
    place.run(&folder, "links.tar", line);
    let fs = place.open("links.tar", "");
    let stat = |path: &str| fs.stat(&VPath::new(path)).unwrap();
    let one = stat("one");
    assert_eq!(one.modified, Some(-149_810_339_500));
    assert_eq!((one.mode, one.kind), (Some(0o750), Kind::File));
    assert_eq!((stat("two").size, stat("two").kind), (3, Kind::File));
    assert_eq!(stat("folder").kind, Kind::LinkToDir);
    assert_eq!(stat("sub/up").link_target.as_deref(), Some("../one"));
    assert_eq!(stat("pipe").kind, Kind::Other);
    for path in ["one", "two", "sub/up", "folder/up"] {
        let mut text = String::new();
        let mut stream = fs.open_read(&VPath::new(path), 0).unwrap();
        stream.read_to_string(&mut text).unwrap();
        assert_eq!(text, "one", "{path}");
    }

    let line = "touch -d '2020-02-03 04:05:06.7 UTC' one
        7z a -snl {} one sub folder >&2";
    place.run(&folder, "links.7z", line);
    let fs = place.open("links.7z", "");
    let one = fs.stat(&VPath::new("one")).unwrap();
    assert_eq!(
        (one.modified, one.mode),
        (Some(1_580_702_706_700), Some(0o750))
    );
    let link = fs.stat(&VPath::new("sub/up")).unwrap();
    assert_eq!(link.link_target.as_deref(), Some("../one"));
    let link = fs.stat(&VPath::new("folder")).unwrap();
    assert_eq!(link.kind, Kind::LinkToDir);

    let line = "TZ=Asia/Taipei touch -d '2020-02-03 04:05:07' one
        TZ=Asia/Taipei zip -qy {} one sub/up";
    place.run(&folder, "links.zip", line);
    let fs = place.open("links.zip", "");
    let one = fs.stat(&VPath::new("one")).unwrap();
    assert_eq!(
        (one.modified, one.mode),
        (Some(1_580_673_907_000), Some(0o750))
    );
    let link = fs.stat(&VPath::new("sub/up")).unwrap();
    assert_eq!(link.link_target.as_deref(), Some("../one"));
}

#[test]
#[ignore = "needs programs"]
fn files_with_holes_are_complete() {
    let place = Place::new();
    let folder = place.folder.path().join("holes");
    std::fs::create_dir(&folder).unwrap();
    let mut file = File::create(folder.join("holes")).unwrap();
    // More pieces than fit into one header.
    for i in 0..60u64 {
        file.seek(SeekFrom::Start(i * 300_000 + 100_000)).unwrap();
        file.write_all(format!("piece {i}").as_bytes()).unwrap();
    }
    file.set_len(20_000_000).unwrap();
    drop(file);
    std::fs::write(folder.join("next"), "next").unwrap();
    let expected = std::fs::read(folder.join("holes")).unwrap();
    for (archive, format) in [
        ("gnu.tar", "gnu"),
        ("pax00.tar", "pax --sparse-version=0.0"),
        ("pax01.tar", "pax --sparse-version=0.1"),
        ("pax10.tar", "pax --sparse-version=1.0"),
    ] {
        let line = format!("tar -cSf {{}} --format={format} holes next");
        place.run(&folder, archive, &line);
        let size = std::fs::metadata(place.folder.path().join(archive)).unwrap();
        assert!(size.len() < 1_000_000, "{archive} has no holes");
        let fs = place.open(archive, "");
        let holes = VPath::new("holes");
        assert_eq!(fs.stat(&holes).unwrap().size, 20_000_000, "{archive}");
        for offset in [0, 100_000, 100_003, 250_000, 17_800_003, 19_999_999] {
            let mut found = Vec::new();
            let mut stream = fs.open_read(&holes, offset).unwrap();
            stream.read_to_end(&mut found).unwrap();
            assert!(found == expected[offset as usize..], "{archive} {offset}");
        }
        let mut stream = fs.open_read(&VPath::new("next"), 0).unwrap();
        let mut next = String::new();
        stream.read_to_string(&mut next).unwrap();
        assert_eq!(next, "next");
    }
}
