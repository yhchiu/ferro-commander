//! Small pictures of files. They are made in the background, only for files
//! that are visible, and kept on the disk for the next time.

mod store;

use crate::{
    copying,
    picture::{
        self, is_picture,
        reading::{self, Problem, Request},
        room::{Rank, Urgency, room},
    },
    settings::Settings,
};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use ferro_core::Location;
use ferro_memory::{Doing, doing};
use ferro_vfs::{Caps, Entry};
use image::DynamicImage;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};
use store::Store;

/// Longest sides in pixels. Others are scaled from the next larger one.
const SIZES: [u32; 3] = [128, 256, 512];
/// Larger files are not read, since that would take too long.
const LARGEST_FILE: u64 = 128 << 20;
const LARGEST_FILE_OF_SERVER: u64 = 24 << 20;
const WORKERS: usize = if cfg!(target_pointer_width = "32") {
    2
} else {
    4
};
/// For all pictures that are not visible, in bytes.
const KEPT: usize = 96 << 20;
/// Files that are known to have no picture, or whose picture is kept.
const REMEMBERED: usize = 20_000;

/// One version of a file, in one size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    /// Server and path
    place: String,
    size: u64,
    modified: Option<i64>,
    pixels: u32,
    /// Whether reading the file would fetch it. No small picture is worth that, but one
    /// that was made before is fine.
    online_only: bool,
}

/// What there is to show for a file.
#[derive(Clone)]
pub enum Thumbnail {
    Picture(TextureHandle),
    /// There will be one.
    Waiting,
    /// The file is no picture or cannot be read.
    None,
}

struct Known {
    texture: Option<TextureHandle>,
    /// The last frame that showed it.
    used: u64,
}

impl Known {
    fn bytes(&self) -> usize {
        let size = |texture: &TextureHandle| texture.size()[0] * texture.size()[1] * 4;
        self.texture.as_ref().map_or(0, size)
    }
}

struct Job {
    key: Key,
    file: Location,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Jobs that are being done, and how to stop them.
    running: Vec<(Key, Arc<AtomicBool>)>,
    is_over: bool,
}

struct Work {
    queue: Mutex<Queue>,
    is_waiting: Condvar,
    store: Store,
}

impl Work {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Made = (Key, Option<ColorImage>);

pub struct Thumbnails {
    context: Context,
    work: Arc<Work>,
    sender: Sender<Made>,
    receiver: Receiver<Made>,
    has_workers: bool,
    known: HashMap<Key, Known>,
    /// What this frame needs and does not have.
    wanted: Vec<Job>,
    frame: u64,
}

impl Thumbnails {
    /// `folder` is where they are kept, if they are.
    pub fn new(context: &Context, folder: Option<PathBuf>, settings: &Settings) -> Self {
        let (sender, receiver) = channel();
        Self {
            context: context.clone(),
            work: Arc::new(Work {
                queue: Mutex::default(),
                is_waiting: Condvar::new(),
                store: Store::new(folder, settings.thumbnail_cache_bytes()),
            }),
            sender,
            receiver,
            has_workers: false,
            known: HashMap::new(),
            wanted: Vec::new(),
            frame: 0,
        }
    }

    /// The picture of a file, for an area whose longer side has that many
    /// pixels. Has to be called again in every frame that shows the file.
    pub fn get(
        &mut self,
        folder: &Location,
        entry: &Entry,
        pixels: f32,
        settings: &Settings,
    ) -> Thumbnail {
        let is_local = folder.fs.caps().has(Caps::LOCAL);
        let limit = if is_local {
            LARGEST_FILE
        } else {
            LARGEST_FILE_OF_SERVER
        };
        // Archives on this computer are fast enough.
        let is_near =
            || is_local || folder.file().is_some() && folder.outermost().fs.caps().has(Caps::LOCAL);
        if entry.kind.is_dir_like()
            || !is_picture(entry)
            || entry.size > limit
            || !settings.server_thumbnails && !is_near()
        {
            return Thumbnail::None;
        }
        let file = folder.child(&entry.name);
        let fits = SIZES.into_iter().find(|&size| size as f32 >= pixels);
        let mut key = Key {
            place: format!("{}{}", file.fs.label(), file.path),
            size: entry.size,
            modified: entry.modified,
            pixels: fits.unwrap_or(SIZES[SIZES.len() - 1]),
            online_only: entry.online_only,
        };
        if let Some(known) = self.known.get_mut(&key) {
            known.used = self.frame;
            return match &known.texture {
                Some(texture) => Thumbnail::Picture(texture.clone()),
                None => Thumbnail::None,
            };
        }
        let job = Job {
            key: key.clone(),
            file,
        };
        self.wanted.push(job);
        // Better than nothing until then, for example while the size changes.
        for size in SIZES {
            key.pixels = size;
            if let Some(known) = self.known.get_mut(&key)
                && let Some(texture) = &known.texture
            {
                known.used = self.frame;
                return Thumbnail::Picture(texture.clone());
            }
        }
        Thumbnail::Waiting
    }

    /// Ends a frame. Work goes on only for what this frame wanted.
    pub fn end_frame(&mut self) {
        for (key, image) in self.receiver.try_iter() {
            let options = TextureOptions::LINEAR;
            let load = |image| self.context.load_texture("thumbnail", image, options);
            let known = Known {
                texture: image.map(load),
                used: self.frame,
            };
            self.known.insert(key, known);
            // Whoever wants it has asked too early.
            self.context.request_repaint();
        }
        let known = &self.known;
        self.wanted.retain(|job| !known.contains_key(&job.key));
        self.forget_some();
        self.frame += 1;

        let mut queue = self.work.queue();
        let keys: HashSet<&Key> = self.wanted.iter().map(|job| &job.key).collect();
        for (key, stop) in &queue.running {
            // This cannot be taken back, since they may be giving up already. A file that is
            // wanted again is read from its start, once they are done.
            if !keys.contains(key) {
                stop.store(true, Ordering::Relaxed);
            }
        }
        let running: HashSet<Key> = queue.running.iter().map(|(key, _)| key.clone()).collect();
        let jobs = std::mem::take(&mut self.wanted).into_iter();
        queue.jobs = jobs.filter(|job| !running.contains(&job.key)).collect();
        if queue.jobs.is_empty() {
            return;
        }
        drop(queue);
        self.work.is_waiting.notify_all();
        if !self.has_workers {
            self.has_workers = true;
            let processors = thread::available_parallelism().map_or(1, usize::from);
            for _ in 0..(processors / 2).clamp(1, WORKERS) {
                let (work, sender) = (self.work.clone(), self.sender.clone());
                let context = self.context.clone();
                let run = move || {
                    let _quiet = copying::quietly();
                    run(&work, &sender, &context)
                };
                let thread = thread::Builder::new().name("thumbnails".to_owned());
                if let Err(error) = thread.spawn(run) {
                    log::error!("cannot start a thread: {error}");
                }
            }
        }
    }

    /// Drops what was not used for the longest time.
    fn forget_some(&mut self) {
        let mut bytes = 0;
        let mut old = Vec::new();
        for (key, known) in &self.known {
            if known.used < self.frame {
                bytes += known.bytes();
                old.push((known.used, key));
            }
        }
        if bytes <= KEPT && old.len() <= REMEMBERED {
            return;
        }
        old.sort_unstable_by_key(|(used, _)| *used);
        let mut count = old.len();
        let mut gone = Vec::new();
        for (_, key) in old {
            // Some room, so that this does not happen in every frame.
            if bytes <= KEPT / 4 * 3 && count <= REMEMBERED / 4 * 3 {
                break;
            }
            bytes -= self.known[key].bytes();
            count -= 1;
            gone.push(key.clone());
        }
        for key in gone {
            self.known.remove(&key);
        }
    }

    /// Files without a picture get another chance.
    pub fn retry(&mut self) {
        self.known.retain(|_, known| known.texture.is_some());
    }

    /// Keeps less or more on the disk from now on.
    pub fn set_limit(&self, settings: &Settings) {
        let (work, limit) = (self.work.clone(), settings.thumbnail_cache_bytes());
        thread::spawn(move || work.store.set_limit(limit));
    }

    /// For tests: whether nothing is being made.
    pub fn is_idle(&self) -> bool {
        let queue = self.work.queue();
        queue.jobs.is_empty() && queue.running.is_empty()
    }
}

impl Drop for Thumbnails {
    fn drop(&mut self) {
        let mut queue = self.work.queue();
        queue.is_over = true;
        queue.jobs.clear();
        for (_, stop) in &queue.running {
            stop.store(true, Ordering::Relaxed);
        }
        drop(queue);
        self.work.is_waiting.notify_all();
    }
}

/// What a thread does until the program ends.
fn run(work: &Work, sender: &Sender<Made>, context: &Context) {
    let mut queue = work.queue();
    while !queue.is_over {
        let Some(job) = queue.jobs.pop_front() else {
            let waiting = work.is_waiting.wait(queue);
            queue = waiting.unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let stop = Arc::new(AtomicBool::new(false));
        queue.running.push((job.key.clone(), stop.clone()));
        drop(queue);

        let busy = doing(Doing::Pictures);
        // Files from anywhere may show errors of the library for pictures.
        let made = catch_unwind(AssertUnwindSafe(|| make(&job, &work.store, &stop)));
        let made = made.unwrap_or(Ok(None));
        drop(busy);

        queue = work.queue();
        queue.running.retain(|(key, _)| *key != job.key);
        if let Ok(image) = made {
            // Fails if the program ends.
            let _ = sender.send((job.key, image));
        }
        context.request_repaint();
    }
}

/// Nobody wants to know anymore.
struct Stopped;

/// Makes the picture of a file, or fetches it if there is one already.
fn make(job: &Job, store: &Store, stop: &AtomicBool) -> Result<Option<ColorImage>, Stopped> {
    if let Some(pixels) = store.read(&job.key) {
        return Ok(Some(picture::to_egui(&pixels)));
    }
    if job.key.online_only {
        return Ok(None);
    }
    let picture = match read(&job.file, &job.key, stop) {
        Ok(picture) => picture,
        Err(_) if stop.load(Ordering::Relaxed) => return Err(Stopped),
        Err(problem) => {
            log::info!("no thumbnail: {problem:?}");
            return Ok(None);
        }
    };
    if let Some(picture) = &picture {
        store.write(&job.key, picture);
    }
    Ok(picture.as_ref().map(picture::to_egui))
}

/// Reads a picture and makes it small, unless the file is not as long as expected.
fn read(file: &Location, key: &Key, stop: &AtomicBool) -> Result<Option<DynamicImage>, Problem> {
    let is_gone = || stop.load(Ordering::Relaxed);
    let request = Request {
        largest: key.pixels,
        urgency: &Urgency::new(Rank::Small),
        // The picture that the user looks at does not have to wait for all of it.
        most: room().limit() / 2,
        is_gone: &is_gone,
    };
    let loaded = reading::read(|| file.read_until(0, &is_gone), key.size, &request)?;
    if loaded.size != key.size {
        return Ok(None);
    }
    let small = loaded.contents.picture(key.pixels)?.image();
    Ok(Some(small))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pane::local, picture::tests::png};
    use ferro_vfs::{
        ErrorKind, Kind, LocalFs, ReadStream, Result, VPath, Vfs, WriteOptions, WriteStream,
    };
    use std::{fs, io, io::Read, path::Path, time::Duration};

    fn folder_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Location) {
        let folder = tempfile::tempdir().unwrap();
        for (name, data) in files {
            fs::write(folder.path().join(name), data).unwrap();
        }
        let place = local(LocalFs::from_native(folder.path()));
        (folder, place)
    }

    fn entry(folder: &Location, name: &str) -> Entry {
        folder.fs.stat(&folder.path.child(name)).unwrap()
    }

    fn wait(thumbnails: &mut Thumbnails, folder: &Location, names: &[&str]) -> Vec<Thumbnail> {
        let entries: Vec<_> = names.iter().map(|name| entry(folder, name)).collect();
        wait_for(thumbnails, folder, &entries)
    }

    /// Asks in every frame until all of them are done.
    fn wait_for(
        thumbnails: &mut Thumbnails,
        folder: &Location,
        entries: &[Entry],
    ) -> Vec<Thumbnail> {
        for _ in 0..2000 {
            let settings = Settings::default();
            let get = |entry| thumbnails.get(folder, entry, 100.0, &settings);
            let found: Vec<_> = entries.iter().map(get).collect();
            thumbnails.end_frame();
            if !found.iter().any(|one| matches!(one, Thumbnail::Waiting)) {
                return found;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("no thumbnails");
    }

    fn size(thumbnail: &Thumbnail) -> [usize; 2] {
        match thumbnail {
            Thumbnail::Picture(texture) => texture.size(),
            _ => panic!("no picture"),
        }
    }

    fn thumbnails(folder: Option<&Path>) -> Thumbnails {
        let folder = folder.map(Path::to_owned);
        Thumbnails::new(&Context::default(), folder, &Settings::default())
    }

    #[test]
    fn thumbnails_are_made_once_for_each_version() {
        let wide = png(3000, 1500);
        let (folder, place) = folder_with(&[("a.png", &wide), ("b.png", b"broken")]);
        let store = tempfile::tempdir().unwrap();
        let mut first = thumbnails(Some(store.path()));
        let found = wait(&mut first, &place, &["a.png", "b.png"]);
        assert_eq!(size(&found[0]), [128, 64]);
        assert!(matches!(found[1], Thumbnail::None));
        assert_eq!(fs::read_dir(store.path()).unwrap().count(), 1);

        // The next run finds it on the disk, even if the file has become
        // unreadable without a change that shows.
        let path = folder.path().join("a.png");
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, vec![b'x'; wide.len()]).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        let mut second = thumbnails(Some(store.path()));
        assert_eq!(size(&wait(&mut second, &place, &["a.png"])[0]), [128, 64]);

        // A new version gets a new one.
        fs::write(&path, png(50, 500)).unwrap();
        assert_eq!(size(&wait(&mut second, &place, &["a.png"])[0]), [13, 128]);

        // Another try after an error, once the user wants it.
        assert_eq!(second.known.len(), 2);
        second
            .known
            .values_mut()
            .for_each(|known| known.texture = None);
        second.retry();
        assert!(second.known.is_empty());
    }

    #[test]
    fn files_in_the_cloud_are_not_fetched() {
        let (_folder, place) =
            folder_with(&[("a.png", &png(3000, 1500)), ("b.png", &png(100, 300))]);
        let store = tempfile::tempdir().unwrap();
        wait(&mut thumbnails(Some(store.path())), &place, &["a.png"]);

        let mut entries = ["a.png", "b.png"].map(|name| entry(&place, name));
        entries
            .iter_mut()
            .for_each(|entry| entry.online_only = true);
        let mut thumbnails = thumbnails(Some(store.path()));
        let found = wait_for(&mut thumbnails, &place, &entries);
        // It was made while the file was still here.
        assert_eq!(size(&found[0]), [128, 64]);
        assert!(matches!(found[1], Thumbnail::None));

        // Somebody has fetched the files.
        let found = wait(&mut thumbnails, &place, &["a.png", "b.png"]);
        assert_eq!(size(&found[1]), [43, 128]);
    }

    #[test]
    fn some_files_get_none() {
        let huge = crate::picture::tests::bitmap_header(60_000, 60_000);
        let (_folder, place) = folder_with(&[("a.txt", b"text"), ("huge.bmp", &huge)]);
        fs::create_dir(_folder.path().join("folder.png")).unwrap();
        let mut thumbnails = thumbnails(None);
        let found = wait(
            &mut thumbnails,
            &place,
            &["a.txt", "huge.bmp", "folder.png"],
        );
        assert!(found.iter().all(|one| matches!(one, Thumbnail::None)));
        // Such a file is not even opened.
        let large = Entry {
            size: LARGEST_FILE + 1,
            ..Entry::new("large.png", Kind::File)
        };
        let found = thumbnails.get(&place, &large, 100.0, &Settings::default());
        assert!(matches!(found, Thumbnail::None) && thumbnails.wanted.is_empty());
    }

    /// A server whose files never end, until they are given up.
    #[derive(Clone, Default)]
    struct Endless {
        opened: Arc<Mutex<Vec<String>>>,
        given_up: Arc<Mutex<usize>>,
        /// Nothing arrives as long as somebody has this.
        gate: Arc<Mutex<()>>,
        /// Nor can files be closed then.
        exit: Arc<Mutex<()>>,
    }

    struct Stream(Endless);

    impl Read for Stream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            drop(self.0.gate.lock().unwrap());
            thread::sleep(Duration::from_millis(1));
            let len = buffer.len().min(1000);
            buffer[..len].fill(0);
            Ok(len)
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            *self.0.given_up.lock().unwrap() += 1;
            drop(self.0.exit.lock().unwrap());
        }
    }

    impl Vfs for Endless {
        fn label(&self) -> String {
            "endless".into()
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn list(&self, _: &VPath) -> Result<Vec<Entry>> {
            Err(ErrorKind::Unsupported.into())
        }
        fn stat(&self, _: &VPath) -> Result<Entry> {
            Err(ErrorKind::Unsupported.into())
        }
        fn open_read(&self, path: &VPath, _: u64) -> Result<ReadStream> {
            self.opened.lock().unwrap().push(path.to_string());
            Ok(Box::new(Stream(self.clone())))
        }
        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            Err(ErrorKind::Unsupported.into())
        }
        fn create_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_file(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove_dir(&self, _: &VPath) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
    }

    fn wait_until(is_done: &dyn Fn() -> bool) {
        for _ in 0..5000 {
            if is_done() {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("it takes too long");
    }

    #[test]
    fn work_that_nobody_wants_is_given_up() {
        let fs = Endless::default();
        let place = Location::new(Arc::new(fs.clone()), VPath::root());
        // Never read to the end, since it is much longer than what is read here
        let file = |n: usize| Entry {
            size: LARGEST_FILE_OF_SERVER,
            ..Entry::new(format!("{n:03}.jpg"), Kind::File)
        };
        let mut thumbnails = thumbnails(None);

        // Files of servers are only read if the user wants that.
        let mut settings = Settings::default();
        let found = thumbnails.get(&place, &file(0), 100.0, &settings);
        assert!(matches!(found, Thumbnail::None));
        settings.server_thumbnails = true;

        let has_opened = |first: &str| {
            let opened = fs.opened.lock().unwrap();
            opened.iter().any(|path| &**path >= first)
        };

        // Scrolls through 500 files, 10 of which are visible at a time. The first ones that
        // are opened take longer than that.
        let closed = fs.gate.lock().unwrap();
        for first in 0..490 {
            for n in first..first + 10 {
                let found = thumbnails.get(&place, &file(n), 100.0, &settings);
                assert!(matches!(found, Thumbnail::Waiting));
            }
            thumbnails.end_frame();
            assert!(thumbnails.work.queue().jobs.len() <= 10);
        }
        wait_until(&|| has_opened("/"));
        // They make room for those that are visible now.
        drop(closed);
        wait_until(&|| has_opened("/490.jpg"));
        // Then another folder is shown.
        thumbnails.end_frame();
        wait_until(&|| thumbnails.is_idle());
        let opened = fs.opened.lock().unwrap();
        assert_eq!(opened.len(), *fs.given_up.lock().unwrap(), "all are closed");
        assert!(opened.len() <= 2 * WORKERS, "{opened:?}");
        assert!(thumbnails.known.is_empty(), "nothing is known of them");
    }

    #[test]
    fn files_that_come_back_into_view_are_read_again() {
        let fs = Endless::default();
        let place = Location::new(Arc::new(fs.clone()), VPath::root());
        let file = Entry {
            size: LARGEST_FILE_OF_SERVER,
            ..Entry::new("a.jpg".to_owned(), Kind::File)
        };
        let settings = Settings {
            server_thumbnails: true,
            ..Settings::default()
        };
        let mut thumbnails = thumbnails(None);
        let opened = || fs.opened.lock().unwrap().len();
        let mut show = |is_visible: bool| {
            if is_visible {
                let found = thumbnails.get(&place, &file, 100.0, &settings);
                assert!(matches!(found, Thumbnail::Waiting));
            }
            thumbnails.end_frame();
        };
        show(true);
        wait_until(&|| opened() == 1);
        // It is given up, and comes back before that has ended.
        let closed = fs.exit.lock().unwrap();
        show(false);
        wait_until(&|| *fs.given_up.lock().unwrap() == 1);
        show(true);
        drop(closed);
        for _ in 0..5000 {
            if opened() == 2 {
                break;
            }
            show(true);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(opened(), 2);
    }

    #[test]
    fn little_is_kept_of_what_is_not_visible() {
        let mut thumbnails = thumbnails(None);
        let image = || ColorImage::filled([512, 512], egui::Color32::RED);
        let key = |n: i64| Key {
            place: n.to_string(),
            size: 1,
            modified: None,
            pixels: 512,
            online_only: false,
        };
        // 1 MB each
        for n in 0..200 {
            thumbnails.sender.send((key(n), Some(image()))).unwrap();
            thumbnails.end_frame();
        }
        let count = thumbnails.known.len();
        assert!((72..=97).contains(&count), "{count}");
        assert!(thumbnails.known.contains_key(&key(199)));
        assert!(!thumbnails.known.contains_key(&key(0)));
        // Everything that is visible stays, however much that is.
        for n in 200..400 {
            thumbnails.sender.send((key(n), Some(image()))).unwrap();
        }
        thumbnails.end_frame();
        assert!((200..400).all(|n| thumbnails.known.contains_key(&key(n))));
    }
}
