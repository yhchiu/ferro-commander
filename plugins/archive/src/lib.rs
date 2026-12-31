//! Archives as file systems: zip, 7z, tar with every usual compression, single
//! compressed files, and with the help of other programs RAR and rare formats.

mod compressed;
mod error;
mod idle;
mod names;
mod pack;
mod password;
mod pipe;
mod places;
mod programs;
mod secret;
mod sevenz;
mod skip;
mod solid;
mod source;
mod tar;
mod tree;
mod verified;
mod zip;

use compressed::Method;
use error::explain;
use ferro_plugin::{
    Choice, Field, FieldKind, FileMode, FileRequest, FileType, Manifest, Plugin, Question, Text,
    User, keys, vfs::*,
};
use source::File;
use std::sync::Arc;
use tree::Tree;

struct ArchivePlugin;

/// How names are encoded that are not in UTF-8.
fn names_field() -> Field {
    let choice = |value: &str, english: &str, chinese: &str| {
        Choice::new(value, Text::new(english).with("zh-TW", chinese))
    };
    let options = vec![
        choice("", "Automatic", "自動判斷"),
        choice("big5", "Traditional Chinese (Big5)", "繁體中文（Big5）"),
        choice("gbk", "Simplified Chinese (GBK)", "簡體中文（GBK）"),
        choice("shift_jis", "Japanese (Shift JIS)", "日文（Shift JIS）"),
        choice("euc-kr", "Korean (EUC-KR)", "韓文（EUC-KR）"),
        choice("cp437", "DOS (437)", "DOS（437）"),
        choice("windows-1252", "Western (1252)", "西歐（1252）"),
        choice("windows-1251", "Cyrillic (1251)", "西里爾字母（1251）"),
        choice("ibm866", "Cyrillic (866)", "西里爾字母（866）"),
    ];
    Field::new(
        "names",
        Text::new("Encoding of names").with("zh-TW", "檔名編碼"),
        FieldKind::Choice { options },
    )
}

/// How small a new archive gets, and whether that can be nothing at all.
fn level_field(can_store: bool) -> Field {
    let choice = |value: &str, english: &str, chinese: &str| {
        Choice::new(value, Text::new(english).with("zh-TW", chinese))
    };
    let mut options = vec![
        choice("store", "None", "不壓縮"),
        choice("fast", "Fast", "快速"),
        choice("normal", "Normal", "一般"),
        choice("best", "Best, but slow", "最小，但較慢"),
    ];
    if !can_store {
        options.remove(0);
    }
    let label = Text::new("Compression").with("zh-TW", "壓縮程度");
    Field::new("level", label, FieldKind::Choice { options }).default_value("normal")
}

fn new_password_field() -> Field {
    let label = Text::new("Password (if the files shall be encrypted)")
        .with("zh-TW", "密碼（要加密才需要填）");
    Field::new(keys::PASSWORD, label, FieldKind::Password)
}

fn hide_names_field() -> Field {
    let label = Text::new("Encrypt the names of the files as well").with("zh-TW", "檔名也加密");
    Field::new("hide_names", label, FieldKind::Toggle)
}

fn file_type(id: &str, english: &str, chinese: &str, endings: &[&str]) -> FileType {
    FileType {
        id: id.into(),
        name: Text::new(english).with("zh-TW", chinese),
        endings: endings.iter().map(|ending| ending.to_string()).collect(),
        fields: vec![names_field()],
        ..FileType::default()
    }
}

/// A type of which there can be new archives.
fn creatable(file_type: FileType, create_fields: Vec<Field>) -> FileType {
    FileType {
        can_create: true,
        create_fields,
        ..file_type
    }
}

impl Plugin for ArchivePlugin {
    fn manifest() -> Manifest {
        Manifest {
            id: "archive".into(),
            name: Text::new("Archives (zip, 7z, tar, rar)")
                .with("zh-TW", "壓縮檔（zip、7z、tar、rar）"),
            version: env!("CARGO_PKG_VERSION").into(),
            files: vec![
                creatable(
                    FileType {
                        can_change: true,
                        ..file_type("zip", "Zip", "Zip", &["zip", "zipx", "jar", "zip.001"])
                    },
                    vec![level_field(true), new_password_field()],
                ),
                creatable(
                    FileType {
                        // The names are always in UTF-16.
                        fields: Vec::new(),
                        ..file_type("7z", "7z", "7z", &["7z", "7z.001"])
                    },
                    vec![level_field(true), new_password_field(), hide_names_field()],
                ),
                creatable(file_type("tar", "Tar", "Tar", &["tar"]), Vec::new()),
                creatable(
                    file_type("tar.gz", "Tar with gzip", "Tar 加 gzip", &["tar.gz", "tgz"]),
                    vec![level_field(false)],
                ),
                creatable(
                    file_type(
                        "tar.bz2",
                        "Tar with bzip2",
                        "Tar 加 bzip2",
                        &["tar.bz2", "tbz2", "tbz"],
                    ),
                    vec![level_field(false)],
                ),
                creatable(
                    file_type("tar.xz", "Tar with xz", "Tar 加 xz", &["tar.xz", "txz"]),
                    vec![level_field(false)],
                ),
                creatable(
                    file_type(
                        "tar.zst",
                        "Tar with Zstandard",
                        "Tar 加 Zstandard",
                        &["tar.zst", "tzst"],
                    ),
                    vec![level_field(false)],
                ),
                file_type("tar.lz", "Tar with lzip", "Tar 加 lzip", &["tar.lz", "tlz"]),
                file_type(
                    "single",
                    "Compressed file",
                    "單一檔案壓縮",
                    &["gz", "bz2", "xz", "zst", "lz"],
                ),
                FileType {
                    fields: Vec::new(),
                    // The number is no part of the name for a folder.
                    ..file_type(
                        "rar",
                        "RAR",
                        "RAR",
                        &["rar", "part1.rar", "part01.rar", "part001.rar"],
                    )
                },
                FileType {
                    fields: Vec::new(),
                    ..file_type(
                        "others",
                        "Other archives and disc images",
                        "其他壓縮檔與光碟映像",
                        &[
                            "arj", "cab", "cpio", "deb", "dmg", "iso", "lha", "lzh", "lzma", "rpm",
                            "squashfs", "taz", "wim", "xar", "z",
                        ],
                    )
                },
            ],
            ..Manifest::default()
        }
    }

    fn open_file(
        request: &FileRequest,
        around: Arc<dyn Vfs>,
        user: &dyn User,
    ) -> Result<Box<dyn Vfs>> {
        if request.mode != FileMode::Open {
            return Ok(Box::new(pack::NewArchive::new(request, around)));
        }
        let file = File::new(around.clone(), request.path.clone())?;
        let mut first = file.read_at(0);
        let start = compressed::beginning(&mut first, 512).map_err(explain)?;
        first.rest();
        let listing = if zip::is_zip(&start) {
            match zip::open(file.clone(), around.clone(), request, user) {
                // Other programs can make archives of several files that are not joined.
                Err(error)
                    if matches!(error.kind, ErrorKind::Damaged | ErrorKind::Unsupported)
                        && programs::has_parts(&*around, request) =>
                {
                    log::info!("7-Zip has to read this: {error}");
                    programs::open(&file, &start, false, &*around, request, user)?
                }
                result => return result,
            }
        } else if start.starts_with(sevenz::SIGNATURE) {
            sevenz::open(file, request, user)?
        } else if tar::is_tar(&start, request) {
            tar::open_plain(file, request)?
        } else if let Some(method) = Method::of(&start) {
            tar::open_packed(method, file, request)?
        } else if !programs::is_no_zip(request, &start) && zip::has_list(&file).map_err(explain)? {
            // A program that unpacks itself.
            return zip::open(file, around, request, user);
        } else {
            let is_rar = programs::is_rar(&file, &start).map_err(explain)?;
            if !is_rar && !programs::is_worth_a_try(request, &start) {
                return Err(ErrorKind::Unsupported.into());
            }
            programs::open(&file, &start, is_rar, &*around, request, user)?
        };
        if let Some(damage) = &listing.damage
            && request.get("damaged") != "true"
        {
            warn(damage, user)?;
        }
        Ok(Box::new(ArchiveFs { listing }))
    }
}

ferro_plugin::export_plugin!(ArchivePlugin);

/// Asks whether to show what there is of a damaged archive.
fn warn(damage: &VfsError, user: &dyn User) -> Result<()> {
    if damage.kind != ErrorKind::Damaged {
        return Err(damage.clone());
    }
    let question = Question {
        title: Text::new("Damaged archive").with("zh-TW", "壓縮檔損壞"),
        text: Text::new("The rest of this archive cannot be read. Files may be missing:")
            .with("zh-TW", "這個壓縮檔後面的部分無法讀取，可能少了一些檔案："),
        detail: damage.to_string(),
        is_risky: true,
        remember: [("damaged".to_owned(), "true".to_owned())].into(),
        accept: Text::new("Show what is there").with("zh-TW", "顯示讀得到的部分"),
        ..Question::default()
    };
    user.ask(&question)
        .map(drop)
        .map_err(|error| match error.kind {
            // The reason is of more use than that nobody could be asked.
            ErrorKind::Cancelled => damage.clone(),
            _ => error,
        })
}

/// What was found in an archive.
struct Listing {
    tree: Tree,
    contents: Arc<dyn Contents>,
    /// Why there may be more than what was found.
    damage: Option<VfsError>,
}

/// Where the data of files comes from if the archive cannot be changed.
trait Contents: Send + Sync {
    /// Opens a file by the number that it has in the [`Tree`].
    fn open(&self, number: usize, offset: u64) -> Result<ReadStream>;
}

struct ArchiveFs {
    listing: Listing,
}

fn read_only<T>() -> Result<T> {
    Err(ErrorKind::ReadOnly.into())
}

impl Vfs for ArchiveFs {
    fn label(&self) -> String {
        String::new()
    }

    fn caps(&self) -> Caps {
        Caps::default()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.listing.tree.list(dir)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.listing.tree.stat(path)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let number = self.listing.tree.file(path)?;
        self.listing.contents.open(number, offset)
    }

    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        read_only()
    }

    fn create_dir(&self, _: &VPath) -> Result<()> {
        read_only()
    }

    fn remove_file(&self, _: &VPath) -> Result<()> {
        read_only()
    }

    fn remove_dir(&self, _: &VPath) -> Result<()> {
        read_only()
    }

    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        read_only()
    }
}
