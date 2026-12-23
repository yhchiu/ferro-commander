//! The files of plugins: finding, loading, installing and removing them.

use crate::background::Task;
use egui::Context;
use ferro_plugin::host::{self, LoadError, LoadedPlugin};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// Below the folder of the user. Files in use cannot be removed on Windows, only moved,
/// so what is not needed anymore waits here for the next start.
const UNUSED: &str = "unused";

/// Where plugins are.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// Where the user can add some. They come before the others.
    pub own: Option<PathBuf>,
    /// Came with the program.
    pub shipped: Vec<PathBuf>,
}

/// A file with a plugin.
pub struct Found {
    pub path: PathBuf,
    /// The same on all systems, see [`host::short_name`].
    pub name: String,
    /// Whether the user added it.
    pub is_own: bool,
    pub state: State,
}

pub enum State {
    Loaded(Arc<LoadedPlugin>),
    /// Turned off by the user.
    Off,
    Failed(LoadError),
}

/// A plugin and the file it was loaded from.
type Known = (PathBuf, Arc<LoadedPlugin>);

enum Work {
    Finding(Task<Vec<Found>>),
    Installing(PathBuf, Task<Result<Known, LoadError>>),
    Removing(PathBuf, Task<()>),
}

/// What has just been done.
pub enum Done {
    Found,
    Installed(Known),
    NotRemoved(ferro_vfs::VfsError),
}

pub struct Files {
    folders: Folders,
    pub found: Vec<Found>,
    /// Everything that has been loaded and is still there. Plugins are never unloaded,
    /// so they are not loaded twice.
    known: Vec<Known>,
    /// Names of those that are turned off.
    off: BTreeSet<String>,
    work: Option<Work>,
    /// Whether to look again after the current work.
    is_outdated: bool,
    /// What could not be installed, and why.
    pub refused: Option<(PathBuf, LoadError)>,
}

impl Files {
    pub fn new(folders: Folders, off: BTreeSet<String>, context: &Context) -> Self {
        let mut files = Self {
            folders,
            found: Vec::new(),
            known: Vec::new(),
            off,
            work: None,
            is_outdated: false,
            refused: None,
        };
        files.find(context, true);
        files
    }

    pub fn own_folder(&self) -> Option<&Path> {
        self.folders.own.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    /// Those that can be used, by their names for the program.
    pub fn loaded(&self) -> Vec<Arc<LoadedPlugin>> {
        let loaded = self.found.iter().filter_map(|file| match &file.state {
            State::Loaded(plugin) => Some(plugin.clone()),
            _ => None,
        });
        let mut loaded: Vec<_> = loaded.collect();
        loaded.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        loaded
    }

    pub fn is_installing(&self) -> bool {
        matches!(self.work, Some(Work::Installing(..)))
    }

    fn find(&mut self, context: &Context, is_first: bool) {
        let (folders, off) = (self.folders.clone(), self.off.clone());
        let known = self.known.clone();
        self.is_outdated = false;
        self.work = Some(Work::Finding(Task::start(context, move || {
            if let Some(own) = folders.own.as_ref().filter(|_| is_first) {
                clean(&own.join(UNUSED));
            }
            Ok(find(&folders, &off, &known))
        })));
    }

    /// Turns off exactly these plugins.
    pub fn set_off(&mut self, off: BTreeSet<String>, context: &Context) {
        if self.off == off {
            return;
        }
        self.off = off;
        self.is_outdated = true;
        self.go_on(context);
    }

    fn go_on(&mut self, context: &Context) {
        if self.is_outdated && self.work.is_none() {
            self.find(context, false);
        }
    }

    /// Copies a plugin into the folder of the user, in place of an older one.
    pub fn install(&mut self, source: PathBuf, context: &Context) {
        let Some(own) = self.folders.own.clone().filter(|_| !self.is_busy()) else {
            return;
        };
        self.refused = None;
        let from = source.clone();
        let task = Task::start(context, move || Ok(install(&from, &own)));
        self.work = Some(Work::Installing(source, task));
    }

    /// Removes a plugin that the user has added.
    pub fn remove(&mut self, path: PathBuf, context: &Context) {
        let Some(own) = self.folders.own.clone().filter(|_| !self.is_busy()) else {
            return;
        };
        let file = path.clone();
        let task = Task::start(context, move || Ok(retire(&file, &own)?));
        self.work = Some(Work::Removing(path, task));
    }

    pub fn poll(&mut self, context: &Context) -> Option<Done> {
        let done = match self.work.take()? {
            Work::Finding(task) => match task.poll() {
                None => {
                    self.work = Some(Work::Finding(task));
                    return None;
                }
                Some(found) => {
                    self.found = found.unwrap_or_default();
                    for file in &self.found {
                        if let State::Failed(error) = &file.state {
                            log::warn!("{}: {error}", file.path.display());
                        }
                    }
                    let loaded = self.found.iter().filter_map(|file| match &file.state {
                        State::Loaded(plugin) => Some((file.path.clone(), plugin.clone())),
                        _ => None,
                    });
                    let is_new = |(path, _): &Known| !self.known.iter().any(|(old, _)| old == path);
                    let new: Vec<_> = loaded.filter(is_new).collect();
                    self.known.extend(new);
                    Done::Found
                }
            },
            Work::Installing(source, task) => match task.poll() {
                None => {
                    self.work = Some(Work::Installing(source, task));
                    return None;
                }
                Some(Ok(Ok((path, plugin)))) => {
                    self.forget(&path);
                    self.known.push((path.clone(), plugin.clone()));
                    self.is_outdated = true;
                    Done::Installed((path, plugin))
                }
                Some(result) => {
                    let error = result.map_or_else(LoadError::Unreadable, |result| {
                        result.err().unwrap_or(LoadError::NotAPlugin)
                    });
                    log::warn!("{}: {error}", source.display());
                    self.refused = Some((source, error));
                    self.go_on(context);
                    return None;
                }
            },
            Work::Removing(path, task) => match task.poll() {
                None => {
                    self.work = Some(Work::Removing(path, task));
                    return None;
                }
                Some(Ok(())) => {
                    self.forget(&path);
                    self.is_outdated = true;
                    self.go_on(context);
                    return None;
                }
                Some(Err(error)) => Done::NotRemoved(error),
            },
        };
        self.go_on(context);
        Some(done)
    }

    fn forget(&mut self, path: &Path) {
        self.known.retain(|(known, _)| known != path);
    }
}

fn find(folders: &Folders, off: &BTreeSet<String>, known: &[Known]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let own = folders.own.iter().map(|folder| (folder, true));
    let shipped = folders.shipped.iter().map(|folder| (folder, false));
    for (folder, is_own) in own.chain(shipped) {
        for path in host::plugin_files(folder) {
            let name = host::short_name(&path).unwrap_or_default().to_owned();
            let state = if off.contains(&name) {
                State::Off
            } else if let Some((_, plugin)) = known.iter().find(|(known, _)| *known == path) {
                State::Loaded(plugin.clone())
            } else {
                // SAFETY: the folders belong to the program or to the user, who could as
                // well replace the program itself.
                match unsafe { LoadedPlugin::load(&path) } {
                    Ok(plugin) => State::Loaded(plugin),
                    Err(error) => State::Failed(error),
                }
            };
            // The first one of a kind counts.
            let is_known = found.iter().any(|old| match (&old.state, &state) {
                (State::Loaded(old), State::Loaded(new)) => old.manifest.id == new.manifest.id,
                (State::Off, State::Off) => old.name == name,
                _ => false,
            });
            if !is_known {
                found.push(Found {
                    path,
                    name,
                    is_own,
                    state,
                });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// A line for each plugin that can be found, and whether all of them can be used.
pub fn list(folders: &Folders, off: &BTreeSet<String>) -> (Vec<String>, bool) {
    let found = find(folders, off, &[]);
    let line = |file: &Found| {
        let state = match &file.state {
            State::Loaded(plugin) => plugin.manifest.version.clone(),
            State::Off => "turned off".to_owned(),
            State::Failed(error) => format!("cannot be used, {error}"),
        };
        format!("{}: {state} ({})", file.name, file.path.display())
    };
    let is_usable = |file: &Found| !matches!(file.state, State::Failed(_));
    (
        found.iter().map(line).collect(),
        found.iter().all(is_usable),
    )
}

/// Deletes what [`unused`] has named, and nothing else that may be there.
fn clean(folder: &Path) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name();
        let is_ours = name.to_str().is_some_and(|name| {
            let (time, name) = name.split_once('-').unwrap_or_default();
            time.parse::<u128>().is_ok() && host::short_name(Path::new(name)).is_some()
        });
        if is_ours {
            // Another window may still use it.
            let _ = fs::remove_file(file.path());
        }
    }
    // Only works if it is empty.
    let _ = fs::remove_dir(folder);
}

/// A new name among the files that are not needed anymore.
fn unused(own: &Path, name: &str) -> io::Result<PathBuf> {
    let folder = own.join(UNUSED);
    fs::create_dir_all(&folder)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let time = time.map_or(0, |time| time.as_nanos());
    Ok(folder.join(format!("{time}-{name}")))
}

/// Takes a file away, even if it is in use.
fn retire(path: &Path, own: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|_| {
        let name = path.file_name().unwrap_or_default();
        fs::rename(path, unused(own, &name.to_string_lossy())?)
    })
}

/// Tries out a copy, so that nothing keeps the original busy, and whatever is wrong with
/// it, the plugins that are there stay as they are.
fn install(source: &Path, own: &Path) -> Result<Known, LoadError> {
    let unreadable = |error: io::Error| LoadError::Unreadable(error.into());
    let mut file = File::open(source).map_err(unreadable)?;
    host::check_file(&mut file)?;
    drop(file);
    let copy = unused(own, &host::file_name("new")).map_err(unreadable)?;
    let result = File::open(source)
        .and_then(|mut file| io::copy(&mut file, &mut File::create(&copy)?))
        .map_err(unreadable)
        .and_then(|_| accept(&copy, own));
    if result.is_err() {
        // On Windows it stays until the next start.
        let _ = fs::remove_file(&copy);
    }
    result.map_err(|error| match error {
        LoadError::Failed(message) => {
            let copy = copy.display().to_string();
            LoadError::Failed(message.replace(&copy, &source.display().to_string()))
        }
        error => error,
    })
}

fn accept(copy: &Path, own: &Path) -> Result<Known, LoadError> {
    let unreadable = |error: io::Error| LoadError::Unreadable(error.into());
    // SAFETY: the user has decided to trust it.
    let plugin = unsafe { LoadedPlugin::load(copy) }?;
    let id = &plugin.manifest.id;
    let is_safe = |character: char| character.is_ascii_alphanumeric() || "-_".contains(character);
    if id.is_empty() || !id.chars().all(is_safe) {
        return Err(LoadError::Failed(format!("{id:?} is no name for a plugin")));
    }
    let path = own.join(host::file_name(id));
    if path.exists() {
        retire(&path, own).map_err(unreadable)?;
    }
    fs::rename(copy, &path).map_err(unreadable)?;
    Ok((path, plugin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> PathBuf {
        let program = std::env::current_exe().unwrap();
        program.parent().unwrap().join(host::file_name("memory"))
    }

    fn names(found: &[Found]) -> Vec<(&str, bool, &'static str)> {
        let names = found.iter().map(|file| {
            let state = match &file.state {
                State::Loaded(_) => "loaded",
                State::Off => "off",
                State::Failed(_) => "failed",
            };
            (&*file.name, file.is_own, state)
        });
        names.collect()
    }

    #[test]
    fn plugins_of_the_user_come_first() {
        let folder = tempfile::tempdir().unwrap();
        let (own, shipped) = (folder.path().join("own"), folder.path().join("shipped"));
        fs::create_dir(&shipped).unwrap();
        fs::copy(library(), shipped.join(host::file_name("memory"))).unwrap();
        fs::write(shipped.join(host::file_name("broken")), "x").unwrap();
        let folders = Folders {
            own: Some(own.clone()),
            shipped: vec![shipped.clone()],
        };
        let found = find(&folders, &BTreeSet::new(), &[]);
        let broken = ("broken", false, "failed");
        assert_eq!(names(&found), [broken, ("memory", false, "loaded")]);

        // It gets its name from what it is, not from its file.
        let source = folder.path().join("download.bin");
        fs::copy(library(), &source).unwrap();
        let (path, plugin) = install(&source, &own).unwrap();
        assert_eq!(path, own.join(host::file_name("memory")));
        let known = [(path.clone(), plugin.clone())];
        let found = find(&folders, &BTreeSet::new(), &known);
        assert_eq!(names(&found), [broken, ("memory", true, "loaded")]);
        let (lines, is_fine) = list(&folders, &BTreeSet::from(["broken".to_owned()]));
        let broken_path = shipped.join(host::file_name("broken"));
        let version = &plugin.manifest.version;
        let expected = [
            format!("broken: turned off ({})", broken_path.display()),
            format!("memory: {version} ({})", path.display()),
        ];
        assert_eq!((lines, is_fine), (expected.to_vec(), true));
        assert!(!list(&folders, &BTreeSet::new()).1);
        let State::Loaded(used) = &found[1].state else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(used, &plugin), "it is loaded only once");
        // And again, over the one that is in use.
        install(&source, &own).unwrap();

        let off = BTreeSet::from(["memory".to_owned()]);
        let found = find(&folders, &off, &known);
        assert_eq!(names(&found), [broken, ("memory", true, "off")]);
        retire(&path, &own).unwrap();
        let found = find(&folders, &BTreeSet::new(), &[]);
        assert_eq!(names(&found), [broken, ("memory", false, "loaded")]);
    }

    #[test]
    fn a_refused_plugin_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("own");
        let (path, _) = install(&library(), &own).unwrap();
        let source = folder.path().join("half");
        let data = fs::read(library()).unwrap();
        fs::write(&source, &data[..data.len() / 2]).unwrap();
        let refusal = install(&source, &own).err().unwrap();
        assert_eq!(refusal, LoadError::Incomplete);
        assert_eq!(fs::read(&path).unwrap(), data);
        let missing = install(&folder.path().join("missing"), &own);
        assert!(matches!(missing, Err(LoadError::Unreadable(_))));
        assert_eq!(host::plugin_files(&own), [path]);
    }

    #[test]
    fn leftovers_are_cleaned_up_but_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path();
        let ours = unused(own, &host::file_name("memory")).unwrap();
        fs::write(&ours, "").unwrap();
        let theirs = [
            own.join(UNUSED).join("2024-notes.txt"),
            own.join(UNUSED).join(host::file_name("spare")),
        ];
        for file in &theirs {
            fs::write(file, "").unwrap();
        }
        clean(&own.join(UNUSED));
        assert!(!ours.exists());
        for file in &theirs {
            assert!(file.exists());
            fs::remove_file(file).unwrap();
        }
        clean(&own.join(UNUSED));
        assert!(!own.join(UNUSED).exists());
    }
}
