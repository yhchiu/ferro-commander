use crate::{
    client::{Call, Client, DEFAULT_REGION, Place, Refusal},
    objects::{Head, Limits},
    upload::Writer,
    xml::Object,
};
use bytes::Bytes;
use ferro_net::http::Reader;
use ferro_plugin::vfs::*;
use futures_util::stream::{self, StreamExt};
use reqwest::{Method, StatusCode, header::RANGE};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Objects that are copied or removed at the same time.
const TOGETHER: usize = 8;

/// The objects of one server, or those of a bucket whose keys begin the same.
///
/// There are no folders on the server. Whatever is before a slash looks like one, and
/// one with nothing in it is an object whose key ends with a slash.
pub struct S3Fs {
    client: Arc<Client>,
    /// The key ends with a slash if there is one.
    root: Place,
    limits: Limits,
    /// Folders that something was taken out of. They would disappear with the last file,
    /// which nobody expects.
    emptied: Mutex<BTreeSet<Place>>,
}

/// What a path leads to.
enum Target {
    /// The list of all buckets.
    Server,
    Bucket(Place),
    /// A file, or a folder without the slash at the end.
    Object(Place),
}

/// What there is.
enum Found {
    File(Head),
    Folder,
}

impl Place {
    /// The marker of a folder, which is also how everything in it begins.
    fn folder(&self) -> Self {
        let slash = if self.key.is_empty() { "" } else { "/" };
        Self {
            bucket: self.bucket.clone(),
            key: format!("{}{slash}", self.key),
        }
    }

    fn with_key(&self, key: impl Into<String>) -> Self {
        Self {
            bucket: self.bucket.clone(),
            key: key.into(),
        }
    }

    /// The folder that something is in. `None` if that is the bucket.
    fn parent(&self) -> Option<Self> {
        let (parent, _) = self.key.rsplit_once('/')?;
        Some(self.with_key(parent))
    }
}

/// Whether something can be the name of an item. Keys can have two slashes in a row.
fn is_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains('/')
}

impl S3Fs {
    /// `root` is the bucket and the folder to show.
    pub fn new(client: Client, root: Place, limits: Limits) -> Self {
        Self {
            client: Arc::new(client),
            root: root.folder(),
            limits,
            emptied: Mutex::default(),
        }
    }

    /// Finds out whether there is such a server and such a folder.
    pub fn greet(&self) -> Result<()> {
        let client = &self.client;
        client.http.wait(async {
            if self.root.bucket.is_empty() {
                return client.buckets().await.map(drop).map_err(VfsError::from);
            }
            let page = client.page(&self.root, false, Some(1), None).await;
            let page = page.map_err(|refusal| match &*refusal.code {
                "NoSuchBucket" => {
                    let text = format!("{}: {}", self.root.bucket, refusal.error.message);
                    VfsError::new(ErrorKind::NotFound, text)
                }
                _ => refusal.into(),
            })?;
            let is_empty = page.files.is_empty() && page.folders.is_empty();
            if is_empty && !self.root.key.is_empty() {
                let file = self.root.key.trim_end_matches('/');
                return Err(match client.head(&self.root.with_key(file)).await? {
                    Some(_) => ErrorKind::NotADirectory.into(),
                    None => VfsError::new(ErrorKind::NotFound, file),
                });
            }
            Ok(())
        })
    }

    fn emptied(&self) -> MutexGuard<'_, BTreeSet<Place>> {
        self.emptied.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether something was taken out of a folder, or out of one in it.
    fn is_emptied(&self, place: &Place) -> bool {
        let start = place.folder();
        let is_there = |folder: &Place| {
            folder.bucket == start.bucket && folder.folder().key.starts_with(&start.key)
        };
        self.emptied().iter().any(is_there)
    }

    /// Lets the folder that something was in stay.
    fn taken_out_of(&self, place: &Place) {
        self.emptied().extend(place.parent());
    }

    fn target(&self, path: &VPath) -> Target {
        let path = path.as_str().trim_start_matches('/');
        let place = if self.root.bucket.is_empty() {
            let (bucket, key) = path.split_once('/').unwrap_or((path, ""));
            Place {
                bucket: bucket.into(),
                key: key.into(),
            }
        } else if path.is_empty() {
            self.root.with_key(self.root.key.trim_end_matches('/'))
        } else {
            self.root.with_key(format!("{}{path}", self.root.key))
        };
        match (&*place.bucket, &*place.key) {
            ("", _) => Target::Server,
            (_, "") => Target::Bucket(place),
            _ => Target::Object(place),
        }
    }

    /// The object for a path that has to be one.
    fn object(&self, path: &VPath) -> Result<Place> {
        match self.target(path) {
            Target::Object(place) => Ok(place),
            Target::Server | Target::Bucket(_) => Err(VfsError::new(
                ErrorKind::Unsupported,
                "this is only possible inside of a bucket",
            )),
        }
    }

    async fn has_folder(&self, place: &Place) -> Result<bool> {
        if self.is_emptied(place) {
            return Ok(true);
        }
        let folder = place.folder();
        let page = self.client.page(&folder, false, Some(1), None).await?;
        Ok(!page.files.is_empty() || !page.folders.is_empty())
    }

    async fn find(&self, place: &Place) -> Result<Found> {
        if let Some(head) = self.client.head(place).await? {
            return Ok(Found::File(head));
        }
        match self.has_folder(place).await? {
            true => Ok(Found::Folder),
            false => Err(ErrorKind::NotFound.into()),
        }
    }

    /// Why something is no folder.
    async fn no_folder(&self, place: &Place) -> VfsError {
        match self.client.head(place).await {
            Ok(Some(_)) => ErrorKind::NotADirectory.into(),
            Ok(None) => ErrorKind::NotFound.into(),
            Err(error) => error,
        }
    }

    async fn folder(&self, place: &Place) -> Result<Vec<Entry>> {
        let start = place.folder();
        let page = self.client.all(&start, false).await?;
        let mut entries = Vec::with_capacity(page.files.len() + page.folders.len());
        let mut names = BTreeSet::new();
        for folder in &page.folders {
            let name = folder.strip_prefix(&start.key);
            let name = name.and_then(|name| name.strip_suffix('/'));
            if let Some(name) = name.filter(|name| is_name(name)) {
                names.insert(name.to_owned());
                entries.push(Entry::new(name, Kind::Dir));
            }
        }
        for file in &page.files {
            // The marker of the folder itself has no name.
            let name = file.key.strip_prefix(&start.key);
            if let Some(name) = name.filter(|name| is_name(name)) {
                entries.push(Entry {
                    size: file.size,
                    modified: file.modified,
                    ..Entry::new(name, Kind::File)
                });
            }
        }
        let is_known = place.key.is_empty() || self.is_emptied(place);
        if page.files.is_empty() && page.folders.is_empty() && !is_known {
            return Err(self.no_folder(place).await);
        }
        for folder in self.emptied().iter() {
            let is_here = folder.bucket == start.bucket;
            let name = folder.key.strip_prefix(&start.key).filter(|_| is_here);
            // One below that lets those above look like folders as well.
            let name = name.and_then(|name| name.split('/').next());
            if let Some(name) = name.filter(|name| is_name(name))
                && names.insert(name.to_owned())
            {
                entries.push(Entry::new(name, Kind::Dir));
            }
        }
        Ok(entries)
    }

    async fn new_bucket(&self, place: &Place) -> Result<()> {
        let region = self.client.region(&place.bucket);
        let mut call = Call::new(Method::PUT, place);
        if self.client.is_amazon() && region != DEFAULT_REGION {
            let text = format!(
                "<CreateBucketConfiguration><LocationConstraint>{region}</LocationConstraint>\
                 </CreateBucketConfiguration>"
            );
            call = call.body(text.into());
        }
        // Amazon does not mind in one region if it is there.
        if self.client.head(place).await?.is_some() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        Ok(self.client.send(&call).await.map(drop)?)
    }

    /// Does something with many objects, several at a time. Returns those that it was
    /// tried with, and the first failure, after which nothing new is begun.
    async fn with_all<T, W>(&self, objects: Vec<T>, work: W) -> (Vec<T>, Result<()>)
    where
        W: AsyncFn(&T) -> Result<(), Refusal>,
    {
        let (work, failure) = (&work, &RefCell::new(None));
        let each = objects.into_iter().map(|object| async move {
            if failure.borrow().is_some() {
                return None;
            }
            if let Err(refusal) = work(&object).await {
                failure.borrow_mut().get_or_insert(VfsError::from(refusal));
            }
            // It may be done in spite of a failure.
            Some(object)
        });
        let results = stream::iter(each).buffer_unordered(TOGETHER);
        let tried = results.filter_map(async |object| object).collect().await;
        (tried, failure.take().map_or(Ok(()), Err))
    }

    async fn delete_all(&self, places: Vec<Place>) -> Result<()> {
        let delete = async |place: &Place| self.client.delete(place).await;
        self.with_all(places, delete).await.1
    }

    async fn move_folder(&self, from: &Place, to: &Place) -> Result<()> {
        let (start, target) = (from.folder(), to.folder());
        let page = self.client.all(&start, true).await?;
        if page.files.is_empty() {
            self.client.put(&target, Bytes::new(), &[], &[]).await?;
        }
        let pairs = page.files.iter().filter_map(|file| {
            let rest = file.key.strip_prefix(&start.key)?;
            Some((file, to.with_key(format!("{}{rest}", target.key))))
        });
        let copy = async |(file, to): &(&Object, Place)| {
            // Not every server can copy the marker of a folder.
            if file.key.ends_with('/') && file.size == 0 {
                return self.client.put(to, Bytes::new(), &[], &[]).await;
            }
            self.client.copy(&from.bucket, file, to, &self.limits).await
        };
        let (copied, result) = self.with_all(pairs.collect(), copy).await;
        if let Err(error) = result {
            // Everything is still where it was.
            let copies = copied.into_iter().map(|(_, to)| to).collect();
            if let Err(error) = self.delete_all(copies).await {
                log::warn!("some copies are left over in {}: {error}", target.key);
            }
            return Err(error);
        }
        let old = copied.iter().filter(|(file, _)| !file.key.ends_with('/'));
        let old = old.map(|(file, _)| from.with_key(&*file.key));
        self.delete_all(old.collect()).await?;
        // The markers come last, those of inner folders first. Servers with real folders
        // have more of them than they tell, and keep those that are not empty.
        let mut keys: Vec<_> = page.files.into_iter().map(|file| file.key).collect();
        let emptied = self.emptied().iter().map(Place::folder).collect::<Vec<_>>();
        let emptied = emptied
            .into_iter()
            .filter(|folder| folder.bucket == from.bucket);
        keys.extend(emptied.map(|folder| folder.key));
        for markers in markers(&start.key, &keys).into_values().rev() {
            let markers = markers.into_iter().map(|key| from.with_key(key));
            self.delete_all(markers.collect()).await?;
        }
        let mut emptied = self.emptied();
        let all = std::mem::take(&mut *emptied);
        let moved = |folder: Place| match folder.folder().key.strip_prefix(&start.key) {
            Some(rest) if folder.bucket == from.bucket => {
                let key = format!("{}{rest}", target.key);
                to.with_key(key.trim_end_matches('/'))
            }
            _ => folder,
        };
        emptied.extend(all.into_iter().map(moved));
        Ok(())
    }
}

impl Vfs for S3Fs {
    fn label(&self) -> String {
        let path = format!("{}/{}", self.root.bucket, self.root.key);
        let path = path.trim_matches('/');
        format!("{}/{path}", self.client.label())
            .trim_end_matches('/')
            .to_owned()
    }

    fn home(&self) -> VPath {
        VPath::root()
    }

    fn caps(&self) -> Caps {
        Caps::WRITE | Caps::RENAME | Caps::WHOLE_FILES | Caps::APPEARS_COMPLETE
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.client.http.wait(async {
            match self.target(dir) {
                Target::Server => {
                    let buckets = self.client.buckets().await?.into_iter();
                    let entry = |(name, created): (String, _)| Entry {
                        modified: created,
                        ..Entry::new(name, Kind::Dir)
                    };
                    Ok(buckets.map(entry).collect())
                }
                Target::Bucket(place) | Target::Object(place) => self.folder(&place).await,
            }
        })
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or("/");
        let folder = Entry::new(name, Kind::Dir);
        if path.is_root() {
            return Ok(folder);
        }
        self.client.http.wait(async {
            match self.target(path) {
                Target::Server => Ok(folder),
                Target::Bucket(place) => match self.client.head(&place).await {
                    Ok(None) => Err(ErrorKind::NotFound.into()),
                    // It is there, but belongs to somebody else.
                    Err(error) if error.kind != ErrorKind::PermissionDenied => Err(error),
                    _ => Ok(folder),
                },
                Target::Object(place) => Ok(match self.find(&place).await? {
                    Found::Folder => folder,
                    Found::File(head) => Entry {
                        size: head.size,
                        modified: head.modified,
                        ..Entry::new(name, Kind::File)
                    },
                }),
            }
        })
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let Target::Object(place) = self.target(path) else {
            return Err(ErrorKind::IsADirectory.into());
        };
        let mut call = Call::new(Method::GET, &place);
        if offset > 0 {
            call = call.header(RANGE.as_str(), format!("bytes={offset}-"));
        }
        let client = &self.client;
        let response = client.http.wait(async {
            match client.send(&call).await {
                Ok(response) => Ok(Some(response)),
                // The file ends before, or right there.
                Err(refusal) if refusal.status == 416 => Ok(None),
                Err(refusal) if refusal.error.kind == ErrorKind::NotFound => {
                    match self.has_folder(&place).await? {
                        true => Err(ErrorKind::IsADirectory.into()),
                        false => Err(refusal.into()),
                    }
                }
                Err(refusal) => Err(VfsError::from(refusal)),
            }
        })?;
        let Some(response) = response else {
            return Ok(Box::new(std::io::empty()));
        };
        let is_whole = response.status() == StatusCode::OK;
        let skip = if is_whole { offset } else { 0 };
        Ok(Box::new(Reader::new(client.http.clone(), response, skip)))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        if options.mode == WriteMode::Append {
            return Err(ErrorKind::Unsupported.into());
        }
        let place = self.object(path)?;
        let old = match self.client.http.wait(self.find(&place)) {
            Ok(Found::Folder) => return Err(ErrorKind::IsADirectory.into()),
            Ok(Found::File(_)) if options.mode == WriteMode::CreateNew => {
                return Err(ErrorKind::AlreadyExists.into());
            }
            Ok(Found::File(head)) => Some(head),
            Err(failure) if failure.kind == ErrorKind::NotFound => None,
            Err(failure) => return Err(failure),
        };
        let old_type = old
            .as_ref()
            .map(Head::content_type)
            .filter(|old| !old.is_empty());
        let content_type = old_type.or_else(|| content_type(path.name().unwrap_or_default()));
        let headers = content_type.map(|text| ("content-type".to_owned(), text.to_owned()));
        let is_new = options.mode == WriteMode::CreateNew;
        Ok(Box::new(Writer::new(
            self.client.clone(),
            place,
            headers.into_iter().collect(),
            is_new,
            options.size,
            &self.limits,
        )))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.client.http.wait(async {
            match self.target(path) {
                Target::Server => Err(ErrorKind::AlreadyExists.into()),
                Target::Bucket(place) => self.new_bucket(&place).await,
                Target::Object(place) => match self.find(&place).await {
                    Ok(_) => Err(ErrorKind::AlreadyExists.into()),
                    Err(error) if error.kind != ErrorKind::NotFound => Err(error),
                    Err(_) => {
                        let marker = place.folder();
                        Ok(self.client.put(&marker, Bytes::new(), &[], &[]).await?)
                    }
                },
            }
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let Target::Object(place) = self.target(path) else {
            return Err(ErrorKind::IsADirectory.into());
        };
        self.client.http.wait(async {
            // The server does not mind if there is nothing.
            if let Found::Folder = self.find(&place).await? {
                return Err(ErrorKind::IsADirectory.into());
            }
            self.client.delete(&place).await?;
            self.taken_out_of(&place);
            Ok(())
        })
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.client.http.wait(async {
            let place = match self.target(path) {
                Target::Server => return Err(ErrorKind::Unsupported.into()),
                Target::Bucket(place) => {
                    let call = Call::new(Method::DELETE, &place);
                    self.client.send(&call).await?;
                    self.emptied()
                        .retain(|folder| folder.bucket != place.bucket);
                    return Ok(());
                }
                Target::Object(place) => place,
            };
            let marker = place.folder();
            let page = self.client.page(&marker, false, Some(2), None).await?;
            let is_marked = page.files.iter().any(|file| file.key == marker.key);
            if page.files.len() > usize::from(is_marked) || !page.folders.is_empty() {
                return Err(ErrorKind::NotEmpty.into());
            }
            let start = &marker.key;
            let is_inside =
                |folder: &Place| folder.bucket == place.bucket && folder.key.starts_with(start);
            if self.emptied().iter().any(is_inside) {
                return Err(ErrorKind::NotEmpty.into());
            }
            if !is_marked && !self.emptied().contains(&place) {
                return Err(self.no_folder(&place).await);
            }
            // Servers with real folders have one even if there was no marker.
            self.client.delete(&marker).await?;
            self.emptied().remove(&place);
            self.taken_out_of(&place);
            Ok(())
        })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let (source, target) = (self.object(from)?, self.object(to)?);
        if to != from && to.starts_with(from) {
            return Err(VfsError::other("a folder cannot be moved into itself"));
        }
        self.client.http.wait(async {
            let found = self.find(&source).await?;
            if source == target {
                return Ok(());
            }
            match self.find(&target).await {
                Ok(_) if !overwrite => return Err(ErrorKind::AlreadyExists.into()),
                Ok(Found::Folder) => return Err(ErrorKind::IsADirectory.into()),
                Ok(Found::File(_)) if matches!(found, Found::Folder) => {
                    return Err(ErrorKind::NotADirectory.into());
                }
                Err(error) if error.kind != ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            match found {
                Found::Folder => self.move_folder(&source, &target).await?,
                Found::File(head) => {
                    let (bucket, object) = (&source.bucket, head.into_object(&source.key));
                    let copy = self.client.copy(bucket, &object, &target, &self.limits);
                    copy.await?;
                    self.client.delete(&source).await?;
                }
            }
            self.taken_out_of(&source);
            Ok(())
        })
    }
}

/// All folders in keys, as far as they begin with `start`, by their depth.
fn markers<'a>(start: &'a str, keys: &'a [String]) -> BTreeMap<usize, BTreeSet<&'a str>> {
    let mut markers = BTreeMap::from([(0, BTreeSet::from([start]))]);
    for key in keys {
        let rest = key.strip_prefix(start).unwrap_or_default();
        for (depth, (index, _)) in rest.match_indices('/').enumerate() {
            let marker = &key[..=start.len() + index];
            markers.entry(depth + 1).or_default().insert(marker);
        }
    }
    markers
}

/// What browsers should do with a file. Servers call everything else just data.
fn content_type(name: &str) -> Option<&'static str> {
    let (_, ending) = name.rsplit_once('.')?;
    Some(match &*ending.to_ascii_lowercase() {
        "txt" | "log" | "md" => "text/plain; charset=utf-8",
        "htm" | "html" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "woff2" => "font/woff2",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;
    use ferro_plugin::ConnectRequest;
    use std::io::{Read, Write};

    /// Everything that is not tiny comes in parts here.
    const LIMITS: Limits = Limits {
        part: 5 << 20,
        blind_part: 5 << 20,
        copy: 6 << 20,
        copied_part: 5 << 20,
    };

    fn servers() -> [(S3Fs, &'static str); 2] {
        let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
        let garage = ("GK000000000000000000000001", format!("{:064}", 1));
        let versity = ("tester", "not-a-secret".to_owned());
        [(3900, garage), (7070, versity)].map(|(port, (user, password))| {
            let mut request = ConnectRequest::default();
            let address = format!("http://{host}:{port}");
            let values = [
                ("host", &*address),
                ("path", "files"),
                ("user", user),
                ("password", &password),
            ];
            for (key, value) in values {
                request.values.insert(key.into(), value.into());
            }
            let name = if port == 3900 { "garage" } else { "versity" };
            (open(&request, LIMITS).unwrap(), name)
        })
    }

    #[test]
    fn folders_are_found_in_keys() {
        let keys = ["a/", "a/b/c/x", "a/b/y", "a/z", "b/c/"].map(str::to_owned);
        let found: Vec<_> = markers("a/", &keys).into_values().collect();
        let expected = [["a/"], ["a/b/"], ["a/b/c/"]];
        assert_eq!(found, expected.map(BTreeSet::from));
    }

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|index| (index / 7 % 251) as u8).collect()
    }

    fn write(fs: &S3Fs, path: &VPath, mode: WriteMode, data: &[u8]) -> Result<()> {
        let mut stream = fs.open_write(path, &WriteOptions::new(mode))?;
        stream.write_all(data)?;
        stream.finish()
    }

    fn read(fs: &S3Fs, path: &VPath) -> Vec<u8> {
        let mut data = Vec::new();
        let mut stream = fs.open_read(path, 0).unwrap();
        stream.read_to_end(&mut data).unwrap();
        data
    }

    /// Uploads that nobody has finished, whose keys contain a text.
    fn left_over(fs: &S3Fs, key: &str) -> usize {
        let call = Call::new(Method::GET, &fs.root).query("uploads", "");
        let answer = fs.client.http.wait(fs.client.text(&call)).unwrap();
        answer.matches(&format!("{key}</Key>")).count()
    }

    #[test]
    #[ignore = "needs servers"]
    fn the_server_copies_large_files_in_parts() {
        for (fs, name) in servers() {
            let folder = VPath::new("/copies");
            fs.create_dir(&folder).unwrap();
            let (from, to) = (folder.child("from.png"), folder.child("to.bin"));
            let data = data((11 << 20) + 5);
            write(&fs, &from, WriteMode::CreateNew, &data).unwrap();
            fs.rename(&from, &to, false).unwrap();
            assert!(read(&fs, &to) == data, "{name}");
            let head = |path| {
                let place = fs.object(path).unwrap();
                fs.client.http.wait(fs.client.head(&place)).unwrap()
            };
            assert!(head(&from).is_none());
            assert_eq!(head(&to).unwrap().content_type(), "image/png", "{name}");
            // What replaces it is of the same kind.
            write(&fs, &to, WriteMode::Overwrite, b"small").unwrap();
            assert_eq!(head(&to).unwrap().content_type(), "image/png", "{name}");
            fs.remove_file(&to).unwrap();
            fs.remove_dir(&folder).unwrap();
        }
    }

    #[test]
    #[ignore = "needs servers"]
    fn unfinished_uploads_are_given_up() {
        for (fs, name) in servers() {
            let path = VPath::new("/unfinished.bin");
            let options = WriteOptions::new(WriteMode::CreateNew);
            let mut stream = fs.open_write(&path, &options).unwrap();
            stream.write_all(&data(11 << 20)).unwrap();
            assert_eq!(left_over(&fs, "unfinished.bin"), 1, "{name}");
            drop(stream);
            assert_eq!(left_over(&fs, "unfinished.bin"), 0, "{name}");
            assert_eq!(fs.stat(&path).unwrap_err().kind, ErrorKind::NotFound);
        }
    }

    #[test]
    #[ignore = "needs servers"]
    fn new_files_do_not_replace_those_that_came_in_between() {
        // Garage does not look at the condition.
        let [_, (fs, _)] = servers();
        for (name, len) in [("small", 10), ("large", 11 << 20)] {
            let path = VPath::new(&format!("/between-{name}"));
            let options = WriteOptions::new(WriteMode::CreateNew);
            let mut stream = fs.open_write(&path, &options).unwrap();
            stream.write_all(&data(len)).unwrap();
            write(&fs, &path, WriteMode::CreateNew, b"first").unwrap();
            let failure = stream.finish().unwrap_err();
            assert_eq!(failure.kind, ErrorKind::AlreadyExists, "{name}: {failure}");
            assert_eq!(read(&fs, &path), b"first");
            assert_eq!(left_over(&fs, &format!("between-{name}")), 0);
            fs.remove_file(&path).unwrap();
        }
    }
}
