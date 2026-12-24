//! Creating links, and finding out where they lead.

use super::*;
use crate::jobs::LinkKind;

/// How many links there can be on the way to something, as on Linux.
const MOST_LINKS: usize = 40;

/// Where something is without any links on the way.
pub(super) fn real_path(
    fs: &dyn Vfs,
    path: &VPath,
    known: &mut HashMap<VPath, VPath>,
) -> Result<VPath> {
    if let Some(native) = fs.native_path(path) {
        return Ok(LocalFs::real_path(&native)?);
    }
    let mut links = 0;
    let mut place = VPath::root();
    let mut names: Vec<_> = path.as_str().rsplit('/').map(str::to_owned).collect();
    while let Some(name) = names.pop() {
        match &name[..] {
            "" | "." => continue,
            ".." => {
                place = place.parent().unwrap_or(place);
                continue;
            }
            _ => {}
        }
        let next = place.child(&name);
        if let Some(real) = known.get(&next) {
            place = real.clone();
            continue;
        }
        let entry = fs.stat(&next)?;
        if !entry.kind.is_link() {
            known.insert(next.clone(), next.clone());
            place = next;
            continue;
        }
        links += 1;
        let target = entry.link_target.filter(|_| links <= MOST_LINKS);
        let Some(target) = target else {
            let reason = "it is unknown where the link leads";
            return Err(VfsError::new(ErrorKind::Unsupported, reason));
        };
        // There may be links on the way to the target, too.
        if target.starts_with('/') {
            place = VPath::root();
        }
        names.extend(target.rsplit('/').map(str::to_owned));
    }
    Ok(place)
}

/// The way from a folder to something, both without links, such as `../other/a`.
fn way(folder: &VPath, item: &VPath) -> String {
    let mut steps = Vec::new();
    let mut common = folder.clone();
    while !item.starts_with(&common) {
        steps.push("..");
        common = common.parent().unwrap_or_default();
    }
    let rest = item.relative_to(&common).unwrap_or_default();
    steps.extend(rest.split('/').filter(|name| !name.is_empty()));
    if steps.is_empty() {
        return ".".to_owned();
    }
    steps.join(if cfg!(windows) { r"\" } else { "/" })
}

/// Something that gets a link.
struct Original {
    path: VPath,
    entry: Entry,
    /// The folder that it really is in.
    folder: VPath,
}

impl Runner<'_> {
    /// Creates links to items in the folder `to`.
    pub(super) fn link(
        &mut self,
        fs: &Arc<dyn Vfs>,
        items: &[VPath],
        to: &Location,
        new_name: Option<&str>,
        kind: LinkKind,
    ) -> Step<()> {
        if !self.prepare_places(fs, items, to)? {
            return Ok(());
        }
        let mut found = Vec::new();
        for path in items {
            self.begin(path, 0);
            let original = self.attempt(path, |runner| {
                if !same_fs(fs, &to.fs) {
                    let reason = "a link cannot lead to another server";
                    return Err(VfsError::new(ErrorKind::Unsupported, reason));
                }
                let entry = fs.stat(path)?;
                if kind == LinkKind::Hard && entry.kind == Kind::Dir {
                    return Err(ErrorKind::IsADirectory.into());
                }
                let folder = path.parent().unwrap_or_default();
                Ok(Original {
                    path: path.clone(),
                    entry,
                    folder: real_path(&**fs, &folder, &mut runner.real_paths)?,
                })
            })?;
            match original {
                Some(original) => found.push(original),
                None => self.shared.lock().progress.skipped += 1,
            }
        }
        self.work_in(fs, to, found.len(), 0, |runner, _, view| {
            let mut skipped = found.len() as u64;
            if let Some(mut names) = runner.read_names(view, &to.path)?
                && let Some(folder) = runner.attempt(&to.path, |runner| {
                    real_path(&**view, &to.path, &mut runner.real_paths)
                })?
            {
                let place = Location::new(view.clone(), to.path.clone());
                for original in &found {
                    runner.begin(&original.path, 0);
                    let name = new_name.unwrap_or(&original.entry.name);
                    let is_done =
                        runner.link_item(original, (&place, &folder), &mut names, name, kind)?;
                    if is_done {
                        runner.item_done();
                        skipped -= 1;
                    }
                }
            }
            let progress = &mut runner.shared.lock().progress;
            progress.skipped += skipped;
            progress.items_total -= skipped;
            Ok(())
        })
    }

    /// Creates one link. Returns whether it is there.
    fn link_item(
        &mut self,
        original: &Original,
        (to, real_folder): (&Location, &VPath),
        names: &mut Names,
        name: &str,
        kind: LinkKind,
    ) -> Step<bool> {
        // What the user is asked about, if there is something of the same name.
        let mut new = original.entry.clone();
        if kind != LinkKind::Hard {
            let is_folder = new.kind.is_dir_like();
            new.kind = if is_folder {
                Kind::LinkToDir
            } else {
                Kind::LinkToFile
            };
            (new.size, new.modified) = (0, None);
        }
        let mut name = name.to_owned();
        let mut replaces = false;
        while let Some(old) = names.0.get(&name).filter(|_| !replaces) {
            // Nothing may take the place of what it leads to.
            let is_itself = original.folder == *real_folder && original.entry.name == name;
            let target = to.path.child(&name);
            let decision = if is_itself {
                Decision::Put(names.free_name(&original.entry, &name), false)
            } else {
                self.decide(
                    (&original.path, &new),
                    &target,
                    old.clone(),
                    names,
                    &name,
                    false,
                )?
            };
            match decision {
                Decision::Put(other, replace) => (name, replaces) = (other, replace),
                _ => return Ok(false),
            }
        }
        let target = to.path.child(&name);
        let is_done = self.attempt(&target, |_| {
            let text = match kind {
                LinkKind::Hard => None,
                LinkKind::Symbolic { is_relative } => {
                    let item = original.folder.child(&original.entry.name);
                    Some(link_text(
                        &*to.fs,
                        &original.path,
                        &item,
                        real_folder,
                        is_relative,
                    ))
                }
            };
            let create = |place: &VPath| match &text {
                Some(text) => to.fs.create_symlink(place, text),
                None => create_hard_link(&*to.fs, &original.path, place),
            };
            if !replaces {
                return create(&target);
            }
            if to.fs.origin().is_some() || !to.fs.caps().has(Caps::RENAME) {
                to.fs.remove_file(&target)?;
                return create(&target);
            }
            let place = part_beside(&target);
            create(&place)?;
            let result = to.fs.rename(&place, &target, true);
            // Renaming does nothing if both are the same file already.
            if result.is_err() || kind == LinkKind::Hard {
                remove_leftover(&*to.fs, &place);
            }
            result
        })?;
        if is_done.is_some() {
            names.insert(&new, &name);
        }
        Ok(is_done.is_some())
    }
}

/// What a symbolic link has to say in order to lead to something. `item` is where that
/// really is, and `folder` is where the link will really be.
fn link_text(
    fs: &dyn Vfs,
    path: &VPath,
    item: &VPath,
    folder: &VPath,
    is_relative: bool,
) -> String {
    // Between two drives of Windows there is no way.
    let drive = |path: &VPath| path.segments().next().map(str::to_ascii_lowercase);
    if is_relative && (cfg!(not(windows)) || drive(item) == drive(folder)) {
        return way(folder, item);
    }
    let native = fs
        .native_path(path)
        .and_then(|_| LocalFs::target_text(path));
    native.unwrap_or_else(|| path.as_str().to_owned())
}

fn create_hard_link(fs: &dyn Vfs, original: &VPath, link: &VPath) -> Result<()> {
    let (Some(original), Some(link)) = (fs.native_path(original), fs.native_path(link)) else {
        return Err(ErrorKind::Unsupported.into());
    };
    Ok(std::fs::hard_link(original, link)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_goes_up_only_as_far_as_needed() {
        let way = |folder, item| way(&VPath::new(folder), &VPath::new(item)).replace('\\', "/");
        assert_eq!(way("/a/b", "/a/b/c"), "c");
        assert_eq!(way("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(way("/a/b", "/a/bc"), "../bc");
        assert_eq!(way("/a/b/c", "/d/e"), "../../../d/e");
        assert_eq!(way("/a/b/c", "/a"), "../..");
        assert_eq!(way("/a", "/a"), ".");
        assert_eq!(way("/", "/a"), "a");
    }
}
