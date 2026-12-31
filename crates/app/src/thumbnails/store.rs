//! Thumbnails on the disk.
//!
//! Every file has a line with what it is made from, and then a small picture.
//! There is one for each file and size, so that a new version replaces the old
//! one. The oldest are removed when all of them take too much room.

use super::Key;
use crate::picture;
use image::{
    DynamicImage,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

const EXTENSION: &str = "thumbnail";
/// While a file is written.
const UNFINISHED: &str = "new";
/// Files that are read as fast as their thumbnails.
const TINY: u64 = 16 << 10;
/// Files are not touched each time they are used.
const RECENT: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Serialize, Deserialize, PartialEq)]
struct Origin {
    place: String,
    size: u64,
    modified: i64,
}

struct Usage {
    limit: u64,
    /// Bytes of all files, once they have been counted.
    used: Option<u64>,
}

pub struct Store {
    folder: Option<PathBuf>,
    usage: Mutex<Usage>,
}

impl Store {
    pub fn new(folder: Option<PathBuf>, limit: u64) -> Self {
        let usage = Mutex::new(Usage { limit, used: None });
        Self { folder, usage }
    }

    /// The file for a thumbnail, and what has to be at its start. Files without
    /// a time cannot be compared with later versions.
    fn place(&self, key: &Key) -> Option<(PathBuf, Origin)> {
        let folder = self.folder.as_ref()?;
        let origin = Origin {
            place: key.place.clone(),
            size: key.size,
            modified: key.modified?,
        };
        // Another version of Rust may count differently. Then they are made anew.
        let mut hasher = DefaultHasher::new();
        (&key.place, key.pixels).hash(&mut hasher);
        let name = format!("{:016x}.{EXTENSION}", hasher.finish());
        Some((folder.join(name), origin))
    }

    pub fn read(&self, key: &Key) -> Option<DynamicImage> {
        let (path, origin) = self.place(key)?;
        let data = fs::read(&path).ok()?;
        let end = data.iter().position(|&byte| byte == b'\n')?;
        let found: Origin = serde_json::from_slice(&data[..end]).ok()?;
        if found != origin {
            return None;
        }
        let picture = picture::decode(&data[end + 1..], key.pixels, 1 << 24).ok()?;
        touch(&path);
        Some(picture.image())
    }

    pub fn write(&self, key: &Key, pixels: &DynamicImage) {
        let Some((path, origin)) = self.place(key) else {
            return;
        };
        if self.usage().limit == 0 || key.size <= TINY {
            return;
        }
        match write(&path, &origin, pixels) {
            Ok(written) => {
                let mut usage = self.usage();
                usage.used = usage.used.map(|used| used + written);
                self.shrink(&mut usage);
            }
            Err(error) => log::warn!("cannot keep a thumbnail: {error}"),
        }
    }

    fn usage(&self) -> MutexGuard<'_, Usage> {
        self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Removes thumbnails if there are too many now.
    pub fn set_limit(&self, limit: u64) {
        let mut usage = self.usage();
        if usage.limit != limit {
            usage.limit = limit;
            self.shrink(&mut usage);
        }
    }

    /// Removes the oldest thumbnails if all of them take too much room.
    fn shrink(&self, usage: &mut Usage) {
        let Some(folder) = &self.folder else { return };
        if usage.used.is_some_and(|used| used <= usage.limit) {
            return;
        }
        let mut files = files(folder);
        let mut used = files.iter().map(|(_, size, _)| size).sum();
        if used > usage.limit {
            files.sort_unstable();
            for (_, size, path) in files {
                // Some room, so that this does not happen for every file.
                if used <= usage.limit / 10 * 9 {
                    break;
                }
                match fs::remove_file(&path) {
                    Ok(()) => used -= size,
                    Err(error) => log::warn!("cannot remove a thumbnail: {error}"),
                }
            }
        }
        usage.used = Some(used);
    }
}

/// Thumbnails that are there: when they were used, their size and path.
fn files(folder: &Path) -> Vec<(SystemTime, u64, PathBuf)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let file = |entry: io::Result<fs::DirEntry>| {
        let path = entry.ok()?.path();
        let extension = path.extension()?;
        let is_ours = extension == EXTENSION || extension == UNFINISHED;
        let metadata = is_ours.then(|| fs::metadata(&path))?.ok()?;
        Some((metadata.modified().ok()?, metadata.len(), path))
    };
    entries.filter_map(file).collect()
}

/// Returns the size of the file.
fn write(path: &Path, origin: &Origin, pixels: &DynamicImage) -> io::Result<u64> {
    let mut data = serde_json::to_vec(origin)?;
    data.push(b'\n');
    let encoded = if pixels.color().has_alpha() {
        let pixels = DynamicImage::from(pixels.to_rgba8());
        pixels.write_with_encoder(PngEncoder::new(&mut data))
    } else {
        let pixels = DynamicImage::from(pixels.to_rgb8());
        pixels.write_with_encoder(JpegEncoder::new_with_quality(&mut data, 88))
    };
    encoded.map_err(io::Error::other)?;
    if let Some(folder) = path.parent() {
        create_private(folder)?;
    }
    // Another window may read it right now.
    let new = path.with_extension(format!("{}.{UNFINISHED}", std::process::id()));
    fs::write(&new, &data)?;
    fs::rename(&new, path)?;
    Ok(data.len() as u64)
}

/// Creates a folder that only the user can look into, since the thumbnails show
/// what is in files that may be private.
fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

/// Notes that a file was used.
fn touch(path: &Path) {
    let now = SystemTime::now();
    let is_recent = fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|time| now.duration_since(time).is_ok_and(|age| age < RECENT));
    if !is_recent {
        let file = fs::File::options().write(true).open(path);
        // Without this it is only removed earlier.
        let _ = file.and_then(|file| file.set_modified(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, RgbImage, RgbaImage};

    fn key(place: &str) -> Key {
        Key {
            place: place.to_owned(),
            size: 100_000,
            modified: Some(1),
            pixels: 128,
            online_only: false,
        }
    }

    fn red() -> DynamicImage {
        RgbImage::from_pixel(128, 64, image::Rgb([255, 0, 0])).into()
    }

    #[test]
    fn a_new_version_replaces_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("a/b");
        let store = Store::new(Some(folder.clone()), 1 << 20);
        let old = key("/a.jpg");
        assert!(store.read(&old).is_none());
        store.write(&old, &red());
        assert_eq!(store.read(&old).unwrap().dimensions(), (128, 64));

        let newer = Key {
            modified: Some(2),
            ..old.clone()
        };
        let longer = Key {
            size: 100_001,
            ..old.clone()
        };
        for changed in [&newer, &longer] {
            assert!(store.read(changed).is_none());
        }
        store.write(&newer, &red());
        assert!(store.read(&newer).is_some() && store.read(&old).is_none());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

        // Another size and another file have their own.
        let larger = Key {
            pixels: 256,
            ..newer.clone()
        };
        assert!(store.read(&larger).is_none());
        store.write(&larger, &red());
        assert!(store.read(&key("/b.jpg")).is_none());
        assert!(store.read(&newer).is_some() && store.read(&larger).is_some());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn transparent_pictures_stay_so() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(Some(folder.path().to_owned()), 1 << 20);
        let clear = RgbaImage::from_pixel(20, 20, image::Rgba([0, 0, 255, 0]));
        store.write(&key("/a.png"), &clear.into());
        let found = store.read(&key("/a.png")).unwrap();
        assert_eq!(found.get_pixel(5, 5).0[3], 0);
    }

    #[test]
    fn broken_files_are_ignored_and_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(Some(folder.path().to_owned()), 1 << 20);
        let key = key("/a.jpg");
        store.write(&key, &red());
        let path = store.place(&key).unwrap().0;
        let good = fs::read(&path).unwrap();
        let start = good.iter().position(|&byte| byte == b'\n').unwrap();
        for broken in [
            &b""[..],
            b"\n",
            b"{}\nabc",
            &good[..start],
            &good[..start + 9],
        ] {
            fs::write(&path, broken).unwrap();
            assert!(store.read(&key).is_none());
        }
        store.write(&key, &red());
        assert!(store.read(&key).is_some());
    }

    #[test]
    fn the_oldest_make_room_for_new_ones() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(Some(folder.path().to_owned()), 1 << 20);
        // Not from this program, and never removed by it.
        let foreign = folder.path().join("notes.txt");
        fs::write(&foreign, vec![0; 50_000]).unwrap();
        let keys: Vec<Key> = (0..20).map(|n| key(&format!("/{n:02}.jpg"))).collect();
        for (days, key) in keys.iter().enumerate() {
            store.write(key, &red());
            let path = store.place(key).unwrap().0;
            let time = SystemTime::now() - RECENT * (100 - days as u32);
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        }
        let used: u64 = files(folder.path()).iter().map(|file| file.1).sum();
        // The first one is used again, so that it is not the oldest.
        assert!(store.read(&keys[0]).is_some());
        let store = Store::new(Some(folder.path().to_owned()), used);
        store.write(&key("/new.jpg"), &red());
        let left: Vec<bool> = keys.iter().map(|key| store.read(key).is_some()).collect();
        assert!(left[0] && !left[1] && left[19]);
        assert!(store.read(&key("/new.jpg")).is_some());
        let now: u64 = files(folder.path()).iter().map(|file| file.1).sum();
        assert!(now <= used && now > used / 2, "{now} of {used}");

        store.set_limit(0);
        assert!(files(folder.path()).is_empty() && foreign.exists());
        store.write(&keys[0], &red());
        assert!(files(folder.path()).is_empty());
    }

    #[test]
    fn some_files_are_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(Some(folder.path().to_owned()), 1 << 20);
        let tiny = Key {
            size: 900,
            ..key("/a.png")
        };
        let timeless = Key {
            modified: None,
            ..key("/a.png")
        };
        for key in [tiny, timeless] {
            store.write(&key, &red());
            assert!(store.read(&key).is_none());
        }
        assert!(files(folder.path()).is_empty());
        let store = Store::new(None, 1 << 20);
        store.write(&key("/a.png"), &red());
        assert!(store.read(&key("/a.png")).is_none());
    }
}
