//! Files that belong to a running program, which has locked them. That way others know that
//! it still runs, however it ends.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::SystemTime,
};

const END: &str = ".txt";

/// Milliseconds since the Unix epoch.
pub fn now() -> i64 {
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    time.map_or(0, |time| time.as_millis() as i64)
}

/// Makes a file for this program. Its name begins with `start`.
pub fn create(folder: &Path, start: &str) -> io::Result<(PathBuf, File)> {
    fs::create_dir_all(folder)?;
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let (time, count) = (now(), COUNTER.fetch_add(1, Ordering::Relaxed));
    let name = format!("{start}{}-{time}-{count}{END}", std::process::id());
    let (path, new) = (folder.join(&name), folder.join(format!("{name}.new")));
    let file = File::create(&new)?;
    // Without that, another program could take it for one that was left.
    file.try_lock()?;
    fs::rename(new, &path)?;
    Ok((path, file))
}

/// Those that programs have left which have ended. Nobody else gets them as long as they are
/// open.
pub fn left(folder: &Path, start: &str) -> impl Iterator<Item = (PathBuf, File)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(move |entry| {
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_str()?;
        if !name.starts_with(start) || !name.ends_with(END) {
            return None;
        }
        let file = File::options().read(true).write(true).open(&path).ok()?;
        // Mostly because that program still runs.
        file.try_lock().ok()?;
        Some((path, file))
    })
}
