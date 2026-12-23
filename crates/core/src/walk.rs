use ferro_vfs::{Entry, Kind, Result, VPath, Vfs};
use std::ops::ControlFlow;

/// Visits everything below `root`, folder by folder. Links are visited but not
/// followed, and neither are folders that `enter` refuses. `visit` gets the folder and the listing or the reason why there is
/// none, and can end the walk.
pub fn walk(
    fs: &dyn Vfs,
    root: &VPath,
    max_depth: usize,
    enter: impl Fn(&Entry) -> bool,
    mut visit: impl FnMut(&VPath, Result<Vec<Entry>>) -> ControlFlow<()>,
) {
    let mut pending = vec![(root.clone(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        let mut listing = fs.list(&dir);
        if let Ok(entries) = &mut listing {
            entries.sort_by(|a, b| crate::sort::natural(&a.name, &b.name));
            if depth < max_depth {
                // The last one is taken first.
                let folders = entries.iter().rev();
                let folders = folders.filter(|e| e.kind == Kind::Dir && enter(e));
                pending.extend(folders.map(|e| (dir.child(&e.name), depth + 1)));
            }
        }
        if visit(&dir, listing).is_break() {
            return;
        }
    }
}
