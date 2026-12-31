//! Folders of programs that ended without cleaning up.

use std::{
    fs::{self, File, Metadata, TryLockError},
    io,
    path::Path,
    time::{Duration, SystemTime},
};

/// Is in the folder of each program, and locked as long as it runs.
const LOCK: &str = "lock";
/// Programs before 1.9.4 have no such file. What nobody has changed for so long belongs to
/// one that has ended.
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

/// The name of the folder of this program.
pub fn name() -> String {
    format!("{PROGRAM}{}", std::process::id())
}

const PROGRAM: &str = "ferro-commander-";
/// Version 1.9.3 had others for files that programs unpacked.
const ARCHIVE: &str = "ferro-archive";

/// Tells other programs that a folder is in use, until the file is closed.
pub fn mark(folder: &Path) -> io::Result<File> {
    let new = folder.join("lock.new");
    let file = File::create(&new)?;
    if let Err(error) = file.try_lock() {
        // Then others cannot lock it either, so they leave the folder alone.
        log::info!("cannot lock {}: {error}", new.display());
    }
    // Nobody ever sees it without the lock.
    fs::rename(new, folder.join(LOCK))?;
    Ok(file)
}

/// Removes a folder with everything in it. As long as anything is left, so is the lock.
pub fn remove(folder: &Path, lock: Option<File>) -> io::Result<()> {
    let mut result = Ok(());
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_name() != LOCK {
            // Windows keeps files that others have open. The rest goes away.
            result = remove_all(&entry.path()).and(result);
        }
    }
    drop(lock);
    result?;
    match fs::remove_file(folder.join(LOCK)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    fs::remove_dir(folder)
}

/// The function of the standard library stops at the first problem, and at files that cannot
/// be changed on old versions of Windows.
fn remove_all(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if info.is_dir() {
        let mut result = Ok(());
        for entry in fs::read_dir(path)? {
            result = remove_all(&entry?.path()).and(result);
        }
        result?;
        return fs::remove_dir(path);
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::FileTypeExt::is_symlink_dir(&info.file_type()) {
            return fs::remove_dir(path);
        }
        let mut permissions = info.permissions();
        if permissions.readonly() && !info.is_symlink() {
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "this is only about Windows"
            )]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
    }
    fs::remove_file(path)
}

/// Removes what is left of other programs in a folder that all of them use.
pub fn clear(around: &Path) {
    let Ok(entries) = fs::read_dir(around) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(process) = name.to_str().and_then(process_of) else {
            continue;
        };
        let path = entry.path();
        match remove_if_left(&path, process) {
            Ok(true) => log::info!("removed {}", path.display()),
            Ok(false) => {}
            Err(error) => log::info!("cannot remove {}: {error}", path.display()),
        }
    }
}

/// Whether a folder has a name of this program, and what that says about the process.
fn process_of(name: &str) -> Option<Option<u32>> {
    if let Some(rest) = name.strip_prefix(PROGRAM) {
        let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let (process, number) = rest.split_once('-').unwrap_or((rest, "0"));
        return (is_number(process) && is_number(number)).then(|| process.parse().ok());
    }
    let rest = name.strip_prefix(ARCHIVE)?;
    let is_random = rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric());
    is_random.then_some(None)
}

fn remove_if_left(folder: &Path, process: Option<u32>) -> io::Result<bool> {
    let info = fs::symlink_metadata(folder)?;
    if !info.is_dir() || !is_own(&info) {
        return Ok(false);
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .open(folder.join(LOCK));
    let lock = match lock {
        Ok(lock) => match lock.try_lock() {
            Ok(()) => Some(lock),
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) => return Err(error),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if process.is_some_and(is_running) || !is_old(folder)? {
                return Ok(false);
            }
            None
        }
        Err(error) => return Err(error),
    };
    remove(folder, lock)?;
    Ok(true)
}

/// Whether this belongs to the user who runs the program.
#[cfg(target_os = "linux")]
fn is_own(info: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    info.uid() == rustix::process::geteuid().as_raw()
}

/// On other systems, each user has their own folder.
#[cfg(not(target_os = "linux"))]
fn is_own(_: &Metadata) -> bool {
    true
}

/// Whether there is a process with this number, whatever it is.
fn is_running(process: u32) -> bool {
    cfg!(target_os = "linux") && Path::new(&format!("/proc/{process}")).exists()
}

/// Whether nobody has written anything in a folder for a long time.
fn is_old(folder: &Path) -> io::Result<bool> {
    let is_recent = |info: &Metadata| {
        let age = |time: SystemTime| time.elapsed().unwrap_or_default();
        info.modified().map_or(true, |time| age(time) < OLD)
    };
    if is_recent(&fs::symlink_metadata(folder)?) {
        return Ok(false);
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let info = entry.metadata()?;
        if is_recent(&info) || info.is_dir() && !is_old(&entry.path())? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn folder(around: &Path, name: &str) -> PathBuf {
        let folder = around.join(name);
        fs::create_dir_all(folder.join("0")).unwrap();
        fs::write(folder.join("0/copy.txt"), "a copy").unwrap();
        folder
    }

    /// Lets a folder and everything in it look as if nobody had used it for some hours.
    fn age(folder: &Path, hours: u64) {
        let time = SystemTime::now() - Duration::from_secs(hours * 3600);
        for path in [&*folder.join("0/copy.txt"), &folder.join("0"), folder] {
            #[cfg(windows)]
            let file = {
                use std::os::windows::fs::OpenOptionsExt;
                // Otherwise folders cannot be opened.
                let mut options = File::options();
                options.write(true).custom_flags(0x0200_0000).open(path)
            };
            #[cfg(not(windows))]
            let file = File::open(path);
            file.unwrap().set_modified(time).unwrap();
        }
    }

    #[test]
    fn only_folders_of_programs_that_ended_go_away() {
        let around = tempfile::tempdir().unwrap();
        let place = |name| folder(around.path(), name);
        // Numbers that no process has.
        let running = place("ferro-commander-4294967290");
        let lock = mark(&running).unwrap();
        let ended = place("ferro-commander-4294967291-2");
        drop(mark(&ended).unwrap());
        #[cfg(windows)]
        {
            let file = ended.join("0/copy.txt");
            let mut permissions = fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(true);
            fs::set_permissions(file, permissions).unwrap();
        }
        let old = ["ferro-commander-4294967292", "ferro-archiveaB3xY9"].map(place);
        old.iter().for_each(|folder| age(folder, 25));
        let new = place("ferro-commander-4294967293");
        age(&new, 25);
        fs::write(new.join("0/copy.txt"), "changed").unwrap();
        let others = [
            "ferro-commander",
            "ferro-commander-",
            "ferro-commander-12x",
            "ferro-commander-12-",
            "ferro-commander-1-2-3",
            "ferro-commander-settings",
            "ferro-archives",
            "ferro-archive-older",
            "Ferro-Commander-12",
            "my ferro-commander-12",
        ]
        .map(place);
        others.iter().for_each(|folder| age(folder, 1000));
        let file = around.path().join("ferro-commander-4294967294");
        fs::write(&file, "a file").unwrap();

        clear(around.path());
        assert!(!ended.exists() && !old.iter().any(|folder| folder.exists()));
        assert!(running.join("0/copy.txt").exists() && new.exists() && file.exists());
        assert!(
            others
                .iter()
                .all(|folder| folder.join("0/copy.txt").exists())
        );
        remove(&running, Some(lock)).unwrap();
        assert!(!running.exists());
        // Nothing is there at all.
        clear(&running);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn links_and_running_programs_are_left_alone() {
        let around = tempfile::tempdir().unwrap();
        let precious = tempfile::tempdir().unwrap();
        let target = folder(precious.path(), "documents");
        age(&target, 1000);
        let link = around.path().join("ferro-commander-4294967290");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // This one has a link in it, which goes away alone.
        let left = folder(around.path(), "ferro-commander-4294967291");
        std::os::unix::fs::symlink(&target, left.join("0/link")).unwrap();
        drop(mark(&left).unwrap());
        // Version 1.9.3 can still run after a day.
        let own = folder(around.path(), &name());
        age(&own, 100);

        clear(around.path());
        assert!(link.exists() && target.join("0/copy.txt").exists());
        assert!(!left.exists() && own.exists());
    }
}
