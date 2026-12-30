use crate::{
    login::Keeping,
    remote::{ACCOUNT, ENDLESS, Remote, reason},
    upload::Writer,
};
use ferro_net::http::Reader;
use ferro_plugin::vfs::*;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{self, Read},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// How long rclone may remember which folder a path leads to. It finds folders by
/// numbers, and would go on to use one that somebody else has renamed or removed.
const MEMORY: Duration = Duration::from_secs(30);

/// How a service differs from others.
#[derive(Debug, Clone, Copy, Default)]
pub struct Habits {
    /// Whether names that differ in case only are the same name.
    pub ignores_case: bool,
    /// Whether there is no time for folders. rclone says now then.
    pub has_no_folder_times: bool,
}

/// The files of an account.
pub struct RcloneFs {
    remote: Arc<Remote>,
    label: String,
    /// The folder to show, without slashes around it.
    root: String,
    habits: Habits,
    /// When rclone has forgotten the last time what it knew.
    forgotten: Mutex<Instant>,
    keeping: Keeping,
    /// Whether the service wants to know the size of a file first. Then rclone puts files
    /// whose size nobody knows into the folder for temporary files.
    needs_sizes: AtomicBool,
}

/// Reads a file of which nobody knows the size, such as a document of Google. If the
/// service breaks off, rclone answers as if that was all.
struct Export {
    remote: Arc<Remote>,
    place: String,
    reader: Reader,
}

impl Read for Export {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(data)?;
        if count == 0 && !data.is_empty() {
            self.remote.http.wait(self.check())?;
        }
        Ok(count)
    }
}

impl Export {
    /// Finds out whether that was all.
    async fn check(&self) -> Result<()> {
        let done = self.remote.order("core/transferred", json!({})).await?;
        let done: Transfers = serde_json::from_value(done)
            .map_err(|error| VfsError::other(format!("rclone talks nonsense: {error}")))?;
        let done = done.transferred.into_iter().flatten();
        let last = done
            .filter(|it| it.name == self.place)
            .max_by_key(|it| it.timestamp);
        match last.map(|it| it.error) {
            Some(error) if !error.is_empty() => Err(reason(&error)),
            _ => Ok(()),
        }
    }
}

#[derive(Deserialize)]
struct Transfers {
    transferred: Option<Vec<Transfer>>,
}

#[derive(Deserialize)]
struct Transfer {
    #[serde(default)]
    name: String,
    #[serde(default)]
    timestamp: i64,
    #[serde(default)]
    error: String,
}

/// What rclone says about an item.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    name: String,
    /// Negative if nobody knows, as for the documents of Google.
    size: i64,
    #[serde(default)]
    mod_time: String,
    is_dir: bool,
}

#[derive(Deserialize)]
struct Items {
    #[serde(default)]
    list: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Found {
    item: Option<Item>,
}

#[derive(Deserialize)]
struct Amounts {
    total: Option<u64>,
    free: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum There {
    Nothing,
    File,
    Folder,
}

fn read<T: serde::de::DeserializeOwned>(answer: Value) -> Result<T> {
    serde_json::from_value(answer)
        .map_err(|error| VfsError::other(format!("rclone answers something new: {error}")))
}

/// Milliseconds since 1970.
fn milliseconds(time: &str) -> Option<i64> {
    let time: jiff::Timestamp = time.parse().ok()?;
    Some(time.as_millisecond())
}

impl RcloneFs {
    /// `root` is the folder to show.
    pub fn new(
        remote: Arc<Remote>,
        label: &str,
        root: &str,
        habits: Habits,
        keeping: Keeping,
    ) -> Self {
        let root = VPath::new(root);
        let root = root.as_str().trim_matches('/');
        Self {
            remote,
            label: format!("{label}/{root}").trim_end_matches('/').to_owned(),
            root: root.to_owned(),
            habits,
            forgotten: Mutex::new(Instant::now()),
            keeping,
            needs_sizes: AtomicBool::new(false),
        }
    }

    /// Finds out whether the service lets us in and there is such a folder.
    pub fn greet(&self) -> Result<()> {
        match self.stat(&VPath::root()) {
            Ok(entry) if entry.kind == Kind::Dir => {
                self.remote.http.wait(async {
                    // The token may have been replaced already.
                    self.keeping.update(&self.remote).await;
                    self.find_out_about_sizes().await;
                });
                Ok(())
            }
            Ok(_) => Err(ErrorKind::NotADirectory.into()),
            Err(error) if error.kind == ErrorKind::NotFound => {
                Err(VfsError::new(ErrorKind::NotFound, &*self.root))
            }
            Err(error) => Err(error),
        }
    }

    async fn find_out_about_sizes(&self) {
        let question = json!({ "fs": ACCOUNT });
        match self.remote.order("operations/fsinfo", question).await {
            Ok(answer) => {
                let takes_any = answer["Features"]["PutStream"].as_bool();
                let needs_sizes = takes_any == Some(false);
                self.needs_sizes.store(needs_sizes, Ordering::Relaxed);
            }
            Err(error) => log::info!("rclone does not know this service: {error}"),
        }
    }

    /// Where rclone has something.
    fn place(&self, path: &VPath) -> String {
        let path = path.as_str().trim_start_matches('/');
        match (&*self.root, path) {
            ("", path) => path.to_owned(),
            (root, "") => root.to_owned(),
            (root, path) => format!("{root}/{path}"),
        }
    }

    async fn forget(&self) -> Result<()> {
        let last = || {
            self.forgotten
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        *last() = Instant::now();
        // This comes now and then, which is just right for that.
        self.keeping.update(&self.remote).await;
        let done = self.remote.order("fscache/clear", json!({})).await;
        done.map(drop)
    }

    /// Before anything that finds something by its path.
    async fn forget_what_is_old(&self) -> Result<()> {
        let last = *self
            .forgotten
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match last.elapsed() > MEMORY {
            true => self.forget().await,
            false => Ok(()),
        }
    }

    /// Carries out an order about one item.
    async fn order(&self, order: &str, path: &VPath, options: Value) -> Result<Value> {
        self.forget_what_is_old().await?;
        let details = json!({ "fs": ACCOUNT, "remote": self.place(path), "opt": options });
        self.remote.order(order, details).await
    }

    /// Finds out what is somewhere. This is much faster than `stat` if there is nothing
    /// and the folder is large.
    async fn look(&self, path: &VPath) -> Result<There> {
        if path.is_root() {
            return Ok(There::Folder);
        }
        self.forget_what_is_old().await?;
        let place = self.place(path);
        let answer = self.remote.file(Method::HEAD, &place, 0).await?;
        match answer.status() {
            StatusCode::OK => Ok(There::File),
            StatusCode::NOT_FOUND => Ok(There::Nothing),
            // A folder, or something else that is wrong. This has no text that says it.
            _ => Ok(match self.find(path).await? {
                None => There::Nothing,
                Some(item) if item.is_dir => There::Folder,
                Some(_) => There::File,
            }),
        }
    }

    async fn find(&self, path: &VPath) -> Result<Option<Item>> {
        let options = json!({ "noMimeType": true });
        let answer = self.order("operations/stat", path, options).await?;
        Ok(read::<Found>(answer)?.item)
    }

    fn entry(&self, name: &str, item: &Item) -> Entry {
        let kind = if item.is_dir { Kind::Dir } else { Kind::File };
        let has_time = !(item.is_dir && self.habits.has_no_folder_times);
        Entry {
            size: match kind {
                Kind::File => u64::try_from(item.size).unwrap_or(0),
                _ => 0,
            },
            modified: milliseconds(&item.mod_time).filter(|_| has_time),
            ..Entry::new(name, kind)
        }
    }

    /// Whether two paths lead to the same item, although they are written differently.
    fn is_same(&self, one: &VPath, other: &VPath) -> bool {
        self.habits.ignores_case && one.as_str().to_lowercase() == other.as_str().to_lowercase()
    }
}

impl Drop for RcloneFs {
    fn drop(&mut self) {
        self.remote.http.wait(self.keeping.update(&self.remote));
    }
}

impl Vfs for RcloneFs {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn home(&self) -> VPath {
        VPath::root()
    }

    fn caps(&self) -> Caps {
        let mut caps = Caps::WRITE
            | Caps::RENAME
            | Caps::SPACE
            | Caps::WHOLE_FILES
            | Caps::APPEARS_COMPLETE
            | Caps::KEEPS_MODIFIED;
        if self.needs_sizes.load(Ordering::Relaxed) {
            caps |= Caps::DRAFTS;
        }
        caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.remote.http.wait(async {
            let options = json!({ "noMimeType": true });
            let answer = match self.order("operations/list", dir, options).await {
                Err(error) if error.kind == ErrorKind::NotFound => {
                    return Err(match self.look(dir).await? {
                        There::File => ErrorKind::NotADirectory.into(),
                        _ => error,
                    });
                }
                answer => answer?,
            };
            let items = read::<Items>(answer)?.list.unwrap_or_default();
            let mut names = BTreeSet::new();
            let mut entries = Vec::with_capacity(items.len());
            for item in &items {
                if names.insert(&*item.name) {
                    entries.push(self.entry(&item.name, item));
                    continue;
                }
                // Google Drive lets several files have the same name. Show the one that
                // rclone takes for that.
                let mut same = entries.iter_mut().filter(|entry| entry.name == item.name);
                if let Some(entry) = same.next()
                    && let Some(item) = self.find(&dir.child(&item.name)).await?
                {
                    *entry = self.entry(&entry.name, &item);
                }
            }
            Ok(entries)
        })
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let item = self.remote.http.wait(self.find(path))?;
        let item = item.ok_or(ErrorKind::NotFound)?;
        Ok(self.entry(path.name().unwrap_or("/"), &item))
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let remote = &self.remote;
        let place = self.place(path);
        if path.is_root() {
            return Err(ErrorKind::IsADirectory.into());
        }
        remote.http.wait(async {
            self.forget_what_is_old().await?;
            let mut response = remote.file(Method::GET, &place, offset).await?;
            if response.status() == StatusCode::NOT_FOUND && offset > 0 {
                // It cannot begin anywhere else with documents of Google.
                response = remote.file(Method::GET, &place, 0).await?;
            }
            let has_length = response.content_length().is_some();
            let skip = match response.status() {
                StatusCode::PARTIAL_CONTENT => 0,
                StatusCode::OK => offset,
                // The file ends before, or right there.
                StatusCode::RANGE_NOT_SATISFIABLE => {
                    return Ok(Box::new(std::io::empty()) as ReadStream);
                }
                _ => return Err(remote.refusal(response).await),
            };
            let reader = Reader::new(remote.http.clone(), response, skip);
            Ok(match has_length {
                true => Box::new(reader) as ReadStream,
                false => Box::new(Export {
                    remote: remote.clone(),
                    place,
                    reader,
                }),
            })
        })
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        if options.mode == WriteMode::Append {
            return Err(ErrorKind::Unsupported.into());
        }
        let is_new = options.mode == WriteMode::CreateNew;
        match self.remote.http.wait(self.look(path))? {
            There::Folder => return Err(ErrorKind::IsADirectory.into()),
            There::File if is_new => return Err(ErrorKind::AlreadyExists.into()),
            _ => {}
        }
        Ok(Box::new(Writer::new(
            self.remote.clone(),
            self.place(path),
            is_new,
            options.size,
            options.meta.modified,
        )))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.remote.http.wait(async {
            // rclone does not mind if there is one.
            if self.look(path).await? != There::Nothing {
                return Err(ErrorKind::AlreadyExists.into());
            }
            let answer = self.order("operations/mkdir", path, Value::Null).await;
            answer.map(drop)
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let order = self.order("operations/deletefile", path, Value::Null);
        self.remote.http.wait(order).map(drop)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        let order = self.order("operations/rmdir", path, Value::Null);
        self.remote.http.wait(order).map(drop)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        if from == to {
            return Ok(());
        }
        self.remote.http.wait(async {
            let there = self.look(from).await?;
            if there == There::Nothing {
                return Err(ErrorKind::NotFound.into());
            }
            // rclone replaces files without asking, and adds to folders.
            if !self.is_same(from, to) {
                let can_replace = overwrite && there == There::File;
                match self.look(to).await? {
                    There::Nothing => {}
                    There::File if can_replace => {}
                    _ => return Err(ErrorKind::AlreadyExists.into()),
                }
            }
            let (from, to) = (self.place(from), self.place(to));
            if there == There::File {
                let order = json!({
                    "srcFs": ACCOUNT, "srcRemote": from,
                    "dstFs": ACCOUNT, "dstRemote": to,
                    // Otherwise it would take files with the same size and time for the
                    // same, and remove the new one.
                    "_config": { "IgnoreTimes": true },
                });
                let order = self
                    .remote
                    .order_within("operations/movefile", order, ENDLESS);
                return order.await.map(drop);
            }
            let order = json!({
                "srcFs": format!("{ACCOUNT}{from}"),
                "dstFs": format!("{ACCOUNT}{to}"),
                "createEmptySrcDirs": true,
                "deleteEmptySrcDirs": true,
            });
            let result = self.remote.order_within("sync/move", order, ENDLESS).await;
            // It would find the folder by the old name as well.
            self.forget().await?;
            result.map(drop)
        })
    }

    fn space(&self, _: &VPath) -> Result<Space> {
        let root = VPath::root();
        let order = self.order("operations/about", &root, Value::Null);
        let amounts: Amounts = read(self.remote.http.wait(order)?)?;
        // Companies may have no limit.
        let (Some(total), Some(free)) = (amounts.total, amounts.free) else {
            return Err(ErrorKind::Unsupported.into());
        };
        Ok(Space { total, free })
    }
}
