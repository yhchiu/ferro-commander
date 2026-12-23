//! Loads the example plugin as a real shared library and uses it through the
//! C ABI, the way the program does.

use ferro_plugin::{
    Answer, ConnectRequest, Nobody, Question, User,
    abi::{self, PluginTable},
    host::{self, LoadError, LoadedPlugin},
    keys,
};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Cargo builds the library next to the test because it is a dev-dependency.
fn library(name: &str) -> PathBuf {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let folder = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    folder.join(format!("{DLL_PREFIX}{name}{DLL_SUFFIX}"))
}

fn plugin() -> Arc<LoadedPlugin> {
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&library("ferro_plugin_memory")) }.unwrap()
}

fn connect(name: &str) -> Result<Arc<dyn Vfs>> {
    let mut request = ConnectRequest::default();
    request.values.insert("name".into(), name.into());
    plugin().connect(&request, &Nobody)
}

fn write(fs: &dyn Vfs, path: &str, mode: WriteMode, data: &[u8]) -> Result<()> {
    let mut stream = fs.open_write(&VPath::new(path), &WriteOptions::new(mode))?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(fs: &dyn Vfs, path: &str, offset: u64) -> Vec<u8> {
    let mut data = Vec::new();
    fs.open_read(&VPath::new(path), offset)
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

#[test]
fn manifest_is_readable() {
    let plugin = plugin();
    assert_eq!(plugin.manifest.id, "memory");
    assert_eq!(plugin.manifest.name.get("zh-TW"), "記憶體");
    assert_eq!(plugin.manifest.name.get("de"), "Memory");
    assert!(plugin.manifest.fields[0].required);
}

#[test]
fn sessions_share_what_the_plugin_keeps() {
    let mut request = ConnectRequest::default();
    request.values.insert("name".into(), "shared".into());
    request.values.insert("password".into(), " p ".into());
    let first = plugin().connect(&request, &Nobody).unwrap();
    first.create_dir(&VPath::new("/a")).unwrap();
    let second = plugin().connect(&request, &Nobody).unwrap();
    assert_eq!(second.list(&VPath::root()).unwrap()[0].name, "a");
    request.values.insert("password".into(), "p".into());
    let error = plugin().connect(&request, &Nobody).err().unwrap();
    assert_eq!(error.kind, ErrorKind::AuthFailed);
}

/// Gives the same answer to every question.
struct Someone {
    answer: Result<Answer>,
    asked: Mutex<Vec<Question>>,
}

impl Someone {
    fn new(answer: Result<Answer>) -> Self {
        Self {
            answer,
            asked: Mutex::default(),
        }
    }
}

impl User for Someone {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.asked.lock().unwrap().push(question.clone());
        self.answer.clone()
    }
}

#[test]
fn questions_reach_the_user_and_answers_the_plugin() {
    let mut request = ConnectRequest::default();
    let mut set = |key: &str, value: &str| {
        request.values.insert(key.into(), value.into());
        request.clone()
    };
    set("name", "asking");
    let first = set(keys::PASSWORD, "geheim 密碼");
    plugin().connect(&first, &Nobody).unwrap();
    let without = set(keys::PASSWORD, "");

    let answer = |password: &str| {
        let values = [(keys::PASSWORD.to_owned(), password.to_owned())];
        Someone::new(Ok(Answer {
            values: values.into(),
        }))
    };
    let user = answer("geheim 密碼");
    plugin().connect(&without, &user).unwrap();
    let asked = user.asked.into_inner().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].title.get("zh-TW"), "需要密碼");
    assert_eq!(asked[0].fields[0].key, keys::PASSWORD);

    let kind = |user: &dyn User| plugin().connect(&without, user).err().unwrap().kind;
    assert_eq!(kind(&answer("wrong")), ErrorKind::AuthFailed);
    assert_eq!(kind(&Nobody), ErrorKind::Cancelled);
    let failing = Someone::new(Err(VfsError::other("no window")));
    let error = plugin().connect(&without, &failing).err().unwrap();
    assert_eq!(error.message, "no window");
}

#[test]
fn whole_surface_works_through_the_abi() {
    let fs = connect("work").unwrap();
    assert_eq!(fs.label(), "mem://work");
    assert!(fs.caps().has(Caps::WRITE) && !fs.caps().has(Caps::LOCAL));

    fs.create_dir(&VPath::new("/文件")).unwrap();
    write(&*fs, "/文件/a.txt", WriteMode::CreateNew, b"hello").unwrap();
    write(&*fs, "/文件/a.txt", WriteMode::Append, b" world").unwrap();
    assert_eq!(read(&*fs, "/文件/a.txt", 0), b"hello world");
    assert_eq!(read(&*fs, "/文件/a.txt", 6), b"world");

    let change = MetaChange {
        modified: Some(42_000),
        mode: None,
    };
    fs.set_meta(&VPath::new("/文件/a.txt"), &change).unwrap();
    let entries = fs.list(&VPath::new("/文件")).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].size, entries[0].modified), (11, Some(42_000)));

    fs.rename(&VPath::new("/文件"), &VPath::new("/docs"), false)
        .unwrap();
    assert_eq!(read(&*fs, "/docs/a.txt", 0), b"hello world");
    fs.remove_file(&VPath::new("/docs/a.txt")).unwrap();
    fs.remove_dir(&VPath::new("/docs")).unwrap();
    assert!(fs.list(&VPath::root()).unwrap().is_empty());
}

#[test]
fn errors_keep_their_kind_and_message() {
    assert_eq!(connect("").err().unwrap().kind, ErrorKind::AuthFailed);
    let fs = connect("errors").unwrap();
    let error = fs.list(&VPath::new("/missing")).unwrap_err();
    assert_eq!(
        error,
        VfsError::new(ErrorKind::NotFound, "no folder /missing")
    );
    write(&*fs, "/a", WriteMode::CreateNew, b"").unwrap();
    let error = write(&*fs, "/a", WriteMode::CreateNew, b"").unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists);
    assert_eq!(
        fs.space(&VPath::root()).unwrap_err().kind,
        ErrorKind::Unsupported
    );
}

#[test]
fn space_is_reported_and_runs_out() {
    let mut request = ConnectRequest::default();
    request.values.insert("name".into(), "small".into());
    request.values.insert("size".into(), "5".into());
    let fs = plugin().connect(&request, &Nobody).unwrap();
    assert!(fs.caps().has(Caps::SPACE));
    write(&*fs, "/a", WriteMode::CreateNew, b"123").unwrap();
    let space = fs.space(&VPath::root()).unwrap();
    assert_eq!((space.total, space.free), (5, 2));
    let error = write(&*fs, "/b", WriteMode::CreateNew, b"456").unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoSpace);
    write(&*fs, "/a", WriteMode::Overwrite, b"12345").unwrap();
}

#[test]
fn a_panic_in_the_plugin_is_an_error() {
    let fs = connect("panic").unwrap();
    let error = fs.open_read(&VPath::new("/panic"), 0).err().unwrap();
    assert!(error.message.contains("asked to panic"), "{error}");
    // The session survives.
    write(&*fs, "/a", WriteMode::CreateNew, b"ok").unwrap();
    assert_eq!(read(&*fs, "/a", 0), b"ok");
}

#[test]
fn an_abandoned_write_leaves_nothing() {
    let fs = connect("abandon").unwrap();
    let options = WriteOptions::new(WriteMode::CreateNew);
    let mut stream = fs.open_write(&VPath::new("/half"), &options).unwrap();
    stream.write_all(b"partial").unwrap();
    drop(stream);
    assert_eq!(
        fs.stat(&VPath::new("/half")).unwrap_err().kind,
        ErrorKind::NotFound
    );
}

#[test]
fn streams_outlive_the_session_handle_and_threads_share_it() {
    let fs = connect("threads").unwrap();
    let threads: Vec<_> = (0..8u8)
        .map(|i| {
            let fs = fs.clone();
            std::thread::spawn(move || {
                let data = vec![i; 300_000];
                write(&*fs, &format!("/{i}"), WriteMode::CreateNew, &data).unwrap();
                assert_eq!(read(&*fs, &format!("/{i}"), 0), data);
            })
        })
        .collect();
    threads
        .into_iter()
        .for_each(|thread| thread.join().unwrap());

    let mut stream = fs.open_read(&VPath::new("/7"), 0).unwrap();
    drop(fs);
    let mut data = Vec::new();
    stream.read_to_end(&mut data).unwrap();
    assert_eq!(data, vec![7; 300_000]);
}

/// Loads the example plugin after changes to its file.
fn load_changed(change: impl FnOnce(&mut Vec<u8>)) -> Result<Arc<LoadedPlugin>, LoadError> {
    let mut data = std::fs::read(library("ferro_plugin_memory")).unwrap();
    change(&mut data);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join(host::file_name("changed"));
    std::fs::write(&file, data).unwrap();
    // SAFETY: whatever is changed, code stays as it is.
    let result = unsafe { LoadedPlugin::load(&file) };
    // It cannot be removed on Windows as long as it is in use.
    let _ = folder.close();
    result
}

#[test]
fn other_files_are_rejected_with_a_reason() {
    let error = |change: fn(&mut Vec<u8>)| load_changed(change).err().unwrap();
    assert!(load_changed(|_| {}).is_ok());
    assert_eq!(
        error(|data| *data = b"not a library".into()),
        LoadError::NotALibrary
    );
    assert_eq!(
        error(|data| data.truncate(data.len() / 2)),
        LoadError::Incomplete
    );
    // As if the plugin came from the future. The first two members of its table are
    // not found anywhere else.
    let newer = |data: &mut Vec<u8>| {
        let table = [size_of::<PluginTable>() as u32, abi::ABI_VERSION];
        let table = table.map(u32::to_le_bytes).concat();
        let places = data.windows(8).enumerate();
        let places = places.filter(|(place, found)| place % 8 == 0 && *found == table);
        let places: Vec<_> = places.map(|(place, _)| place).collect();
        for place in places {
            data[place + 4] = 7;
        }
    };
    assert_eq!(error(newer), LoadError::OtherVersion(Some(7)));
    let without_entry = |data: &mut Vec<u8>| {
        let name = abi::ENTRY_SYMBOL.as_bytes();
        while let Some(place) = data.windows(name.len()).position(|found| found == name) {
            data[place] = b'x';
        }
    };
    assert_eq!(error(without_entry), LoadError::NotAPlugin);
    // SAFETY: there is nothing to load.
    let missing = unsafe { LoadedPlugin::load(Path::new("missing")) };
    let missing = VfsError::from(missing.err().unwrap());
    assert_eq!(missing.kind, ErrorKind::NotFound);
}

#[test]
fn only_files_with_the_right_name_are_plugins() {
    let folder = tempfile::tempdir().unwrap();
    let plugin = folder.path().join(host::file_name("b"));
    for file in [
        &plugin,
        &folder.path().join(host::file_name("a")),
        &folder.path().join("readme.txt"),
        &library("other"),
    ] {
        let file = folder.path().join(file.file_name().unwrap());
        std::fs::write(file, b"").unwrap();
    }
    let files = host::plugin_files(folder.path());
    let names = files.iter().map(|file| host::short_name(file));
    assert_eq!(names.collect::<Vec<_>>(), [Some("a"), Some("b")]);
    assert_eq!(host::plugin_files(&folder.path().join("missing")).len(), 0);
}

#[test]
fn keeps_the_promises_of_the_trait() {
    conformance::check(&*connect("conformance").unwrap(), &VPath::root());
}
