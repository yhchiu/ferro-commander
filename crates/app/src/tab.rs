//! One folder with its cursor, marks and history.

use crate::{background::Task, grid::Grid, settings::View};
use egui::Context;
use ferro_core::{
    Location,
    pattern::Pattern,
    sort::{self, Column},
};
use ferro_vfs::{Caps, Entry, ErrorKind, Space, VPath, Vfs, VfsError};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

struct Listing {
    entries: Vec<Entry>,
    space: Option<Space>,
}

/// How a loaded folder changes the history.
#[derive(Clone, Copy)]
enum Step {
    New,
    Stay,
    To(usize),
}

struct Loading {
    task: Task<Listing>,
    to: Location,
    /// Name for the cursor.
    select: Option<String>,
    step: Step,
    started: Instant,
}

struct Visited {
    location: Location,
    cursor: Option<String>,
}

/// What became of loading a folder.
pub enum Arrival {
    Loaded,
    Failed(Location, VfsError),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row<'a> {
    /// Leads to the folder above.
    Parent,
    Entry(&'a Entry),
}

pub struct Tab {
    pub location: Location,
    /// Sorted.
    entries: Vec<Entry>,
    /// Indices of the entries that pass the filters.
    visible: Vec<usize>,
    pub space: Option<Space>,
    /// Index of a row.
    cursor: usize,
    marked: HashSet<String>,
    /// Kept because adding up many sizes takes too long for every frame.
    marked_size: OnceCell<u64>,
    /// What folders hold, as far as it was asked for.
    folder_sizes: HashMap<String, u64>,
    pub sort: (Column, bool),
    view: View,
    /// The entries whose names probably need the most room.
    widest: OnceCell<Vec<usize>>,
    filter: String,
    show_hidden: bool,
    history: Vec<Visited>,
    /// Place in the history.
    now: usize,
    loading: Option<Loading>,
    /// Whether something was ever loaded.
    pub is_loaded: bool,
    /// The cursor moved and must be visible.
    pub reveal: bool,
    /// How the list was drawn last, which tells where keys lead to.
    pub grid: Grid,
    /// When the folder was read and how long that took.
    read: (Instant, Duration),
}

impl Tab {
    pub fn new(location: Location, show_hidden: bool, context: &Context) -> Self {
        let mut tab = Self {
            location: location.clone(),
            entries: Vec::new(),
            visible: Vec::new(),
            space: None,
            cursor: 0,
            marked: HashSet::new(),
            marked_size: OnceCell::new(),
            folder_sizes: HashMap::new(),
            sort: (Column::Name, false),
            view: View::default(),
            widest: OnceCell::new(),
            filter: String::new(),
            show_hidden,
            history: Vec::new(),
            now: 0,
            loading: None,
            is_loaded: false,
            reveal: true,
            grid: Grid::default(),
            read: (Instant::now(), Duration::ZERO),
        };
        tab.go(location, None, context);
        tab
    }

    /// A tab with the same folder and look.
    pub fn duplicate(&self, context: &Context) -> Self {
        let mut tab = Self::new(self.location.clone(), self.show_hidden, context);
        tab.sort = self.sort;
        tab.view = self.view;
        tab.set_loading_select(self.current().map(|entry| entry.name.clone()));
        tab
    }

    // Loading

    pub fn go(&mut self, to: Location, select: Option<String>, context: &Context) {
        self.load(to, select, Step::New, context);
    }

    pub fn reload(&mut self, context: &Context) {
        self.load(self.location.clone(), None, Step::Stay, context);
    }

    /// Reloads and puts the cursor on something new.
    pub fn reload_at(&mut self, name: String, context: &Context) {
        self.load(self.location.clone(), Some(name), Step::Stay, context);
    }

    pub fn back(&mut self, context: &Context) {
        if self.can_go_back() {
            self.travel(self.now - 1, context);
        }
    }

    pub fn forward(&mut self, context: &Context) {
        if self.can_go_forward() {
            self.travel(self.now + 1, context);
        }
    }

    /// Lets go of a file system for good. `home` takes the place of its folders.
    pub fn forget(&mut self, fs: &Arc<dyn Vfs>, home: Location, context: &Context) {
        let is_on_it = |location: &Location| Arc::ptr_eq(&location.fs, fs);
        if self.loading.as_ref().is_some_and(|l| is_on_it(&l.to)) {
            self.loading = None;
        }
        let before = self.history.iter().take(self.now + 1);
        let kept = before.filter(|v| !is_on_it(&v.location)).count();
        self.history.retain(|v| !is_on_it(&v.location));
        self.now = kept.saturating_sub(1);
        if is_on_it(&self.location) {
            self.location = home.clone();
            self.entries.clear();
            self.folder_sizes.clear();
            self.unmark_all();
            self.arrange();
            self.clamp();
            self.history.truncate(kept);
            self.history.push(Visited {
                location: home,
                cursor: None,
            });
            self.now = kept;
            self.reload(context);
        }
    }

    fn travel(&mut self, index: usize, context: &Context) {
        let Visited { location, cursor } = &self.history[index];
        self.load(location.clone(), cursor.clone(), Step::To(index), context);
    }

    pub fn can_go_back(&self) -> bool {
        self.now > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.now + 1 < self.history.len()
    }

    pub fn go_up(&mut self, context: &Context) {
        if let Some(parent) = self.location.path.parent() {
            let name = self.location.path.name().map(str::to_owned);
            self.go(
                Location::new(self.location.fs.clone(), parent),
                name,
                context,
            );
        }
    }

    fn load(&mut self, to: Location, select: Option<String>, step: Step, context: &Context) {
        let place = to.clone();
        let task = Task::start(context, move || {
            let entries = place.fs.list(&place.path)?;
            let space = if place.fs.caps().has(Caps::SPACE) {
                place.fs.space(&place.path).ok()
            } else {
                None
            };
            Ok(Listing { entries, space })
        });
        // An automatic reload must not lose where the user wants to go.
        if let (Step::Stay, Some(loading)) = (step, &self.loading)
            && !matches!(loading.step, Step::Stay)
        {
            return;
        }
        self.loading = Some(Loading {
            task,
            to,
            select,
            step,
            started: Instant::now(),
        });
    }

    fn set_loading_select(&mut self, name: Option<String>) {
        if let Some(loading) = &mut self.loading {
            loading.select = name;
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Where the user is going and for how long, unless it is just a reload.
    pub fn destination(&self) -> Option<(&Location, Duration)> {
        self.loading
            .as_ref()
            .filter(|loading| !matches!(loading.step, Step::Stay))
            .map(|loading| (&loading.to, loading.started.elapsed()))
    }

    pub fn stop_loading(&mut self) {
        self.loading = None;
    }

    /// Whether an automatic reload would not keep the computer busy.
    pub fn may_reload(&self) -> bool {
        let (when, duration) = self.read;
        when.elapsed() >= (duration * 10).max(Duration::from_millis(250))
    }

    pub fn poll(&mut self) -> Option<Arrival> {
        let result = self.loading.as_ref()?.task.poll()?;
        let loading = self.loading.take()?;
        self.read = (Instant::now(), loading.started.elapsed());
        let listing = match result {
            Ok(listing) => listing,
            Err(error) => return Some(Arrival::Failed(loading.to, error)),
        };
        self.is_loaded = true;
        self.space = listing.space;
        self.marked_size.take();
        let before = self.current().map(|entry| entry.name.clone());
        let select = loading.select;
        match loading.step {
            Step::Stay => {
                let exists: HashSet<_> = listing.entries.iter().map(|e| &e.name).collect();
                self.marked.retain(|name| exists.contains(name));
                self.folder_sizes.retain(|name, _| exists.contains(name));
                let position = self.cursor;
                self.entries = listing.entries;
                self.arrange();
                match select {
                    Some(name) => self.select(&name),
                    // If the item is gone, the cursor stays at its height.
                    None => {
                        self.cursor = before.and_then(|name| self.find(&name)).unwrap_or(position);
                    }
                }
                self.clamp();
            }
            Step::New | Step::To(_) => {
                if let Some(visited) = self.history.get_mut(self.now) {
                    visited.cursor = before;
                }
                if let Step::To(index) = loading.step {
                    self.now = index;
                } else if self.history.is_empty() || self.location != loading.to {
                    self.history.truncate(self.now + 1);
                    self.history.push(Visited {
                        location: loading.to.clone(),
                        cursor: None,
                    });
                    self.now = self.history.len() - 1;
                }
                self.location = loading.to;
                self.entries = listing.entries;
                self.marked.clear();
                self.folder_sizes.clear();
                self.filter.clear();
                self.cursor = 0;
                self.arrange();
                if let Some(name) = select {
                    self.select(&name);
                }
                self.reveal = true;
            }
        }
        Some(Arrival::Loaded)
    }

    /// Where to go instead of a folder that cannot be shown: the next one above
    /// that might still exist.
    pub fn refuge(&self, failed: &Location, error: &VfsError) -> Option<Location> {
        let is_gone = match error.kind {
            ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::Other => true,
            // What Windows says about a folder that is just being deleted.
            ErrorKind::PermissionDenied => self.is_loaded,
            _ => false,
        };
        (is_gone && *failed == self.location)
            .then(|| failed.path.parent())
            .flatten()
            .map(|parent| Location::new(failed.fs.clone(), parent))
    }

    // Rows

    fn arrange(&mut self) {
        self.widest.take();
        sort::sort(&mut self.entries, self.sort.0, self.sort.1);
        if self.sort.0 == Column::Size && !self.folder_sizes.is_empty() {
            let sizes = &self.folder_sizes;
            let folders = self.entries.iter().take_while(|e| e.kind.is_dir_like());
            let count = folders.count();
            self.entries[..count].sort_by_key(|e| sizes.get(&e.name).copied().unwrap_or_default());
            if self.sort.1 {
                self.entries[..count].reverse();
            }
        }
        let pattern = Pattern::new(&self.filter);
        self.visible = (0..self.entries.len())
            .filter(|&index| {
                let entry = &self.entries[index];
                (self.show_hidden || !entry.hidden)
                    && (self.filter.is_empty() || pattern.matches(&entry.name))
            })
            .collect();
    }

    /// Arranges the rows anew and keeps the cursor on its item.
    fn rearrange(&mut self) {
        let name = self.current().map(|entry| entry.name.clone());
        self.arrange();
        match name.and_then(|name| self.find(&name)) {
            Some(row) => self.cursor = row,
            // The first real match is what the user is looking for.
            None if !self.filter.is_empty() => self.cursor = self.parent_rows(),
            None => {}
        }
        self.clamp();
        self.reveal = true;
    }

    pub fn sort_by(&mut self, column: Column) {
        let descending = self.sort.0 == column && !self.sort.1;
        self.sort = (column, descending);
        self.rearrange();
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.reveal = true;
    }

    /// Entries among which the longest name is, as far as that can be told
    /// without measuring all of them.
    pub fn widest(&self) -> impl Iterator<Item = &Entry> {
        const CANDIDATES: usize = 24;
        let widest = self.widest.get_or_init(|| {
            // Letters of Asian scripts are twice as wide as Latin ones.
            let width = |text: &str| -> usize {
                let wide = |c: char| if c >= '\u{1100}' { 2 } else { 1 };
                text.chars().map(wide).sum()
            };
            let mut all: Vec<_> = self
                .visible
                .iter()
                .map(|&index| (width(&self.entries[index].name), index))
                .collect();
            if all.len() > CANDIDATES {
                all.select_nth_unstable_by(CANDIDATES, |a, b| b.cmp(a));
                all.truncate(CANDIDATES);
            }
            all.into_iter().map(|(_, index)| index).collect()
        });
        widest.iter().map(|&index| &self.entries[index])
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: String) {
        if filter != self.filter {
            self.filter = filter;
            self.rearrange();
        }
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if show != self.show_hidden {
            self.show_hidden = show;
            self.rearrange();
        }
    }

    pub fn set_folder_size(&mut self, name: String, size: u64) {
        self.folder_sizes.insert(name, size);
        self.marked_size.take();
        if self.sort.0 == Column::Size {
            self.rearrange();
        }
    }

    /// 1 if there is a row for the folder above.
    fn parent_rows(&self) -> usize {
        usize::from(!self.location.path.is_root())
    }

    pub fn row_count(&self) -> usize {
        self.parent_rows() + self.visible.len()
    }

    pub fn row(&self, index: usize) -> Option<Row<'_>> {
        match index.checked_sub(self.parent_rows()) {
            None => Some(Row::Parent),
            Some(index) => {
                let entry = *self.visible.get(index)?;
                Some(Row::Entry(&self.entries[entry]))
            }
        }
    }

    /// The row of an item.
    fn find(&self, name: &str) -> Option<usize> {
        let position = self
            .visible
            .iter()
            .position(|&index| self.entries[index].name == name)?;
        Some(position + self.parent_rows())
    }

    /// Everything in the folder, shown or not.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn shown_count(&self) -> usize {
        self.visible.len()
    }

    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        self.visible.iter().map(|&index| &self.entries[index])
    }

    // Cursor

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The item under the cursor, unless that is the way up.
    pub fn current(&self) -> Option<&Entry> {
        match self.row(self.cursor)? {
            Row::Parent => None,
            Row::Entry(entry) => Some(entry),
        }
    }

    fn clamp(&mut self) {
        self.cursor = self.cursor.min(self.row_count().saturating_sub(1));
    }

    pub fn set_cursor(&mut self, row: usize) {
        self.cursor = row;
        self.clamp();
        self.reveal = true;
    }

    pub fn select(&mut self, name: &str) {
        if let Some(row) = self.find(name) {
            self.set_cursor(row);
        }
    }

    /// Moves the cursor. `mark` gives all rows on the way the opposite of what
    /// the first one has.
    pub fn move_cursor(&mut self, to: usize, mark: bool) {
        let from = self.cursor;
        self.set_cursor(to);
        if !mark {
            return;
        }
        let to = self.cursor;
        // At the end of the list, the last row is on the way too.
        let rows = match from.cmp(&to) {
            std::cmp::Ordering::Less if to + 1 == self.row_count() && to - from > 1 => from..to + 1,
            std::cmp::Ordering::Less => from..to,
            std::cmp::Ordering::Greater => to + 1..from + 1,
            std::cmp::Ordering::Equal => from..from + 1,
        };
        let set = match self.row(from) {
            Some(Row::Entry(entry)) => !self.is_marked(&entry.name),
            _ => true,
        };
        self.mark_rows(rows, set);
    }

    // Marks

    pub fn is_marked(&self, name: &str) -> bool {
        self.marked.contains(name)
    }

    pub fn marked_count(&self) -> usize {
        self.marked.len()
    }

    pub fn mark_rows(&mut self, rows: impl Iterator<Item = usize>, set: bool) {
        for row in rows {
            if let Some(Row::Entry(entry)) = self.row(row) {
                let name = entry.name.clone();
                self.set_marked(name, set);
            }
        }
    }

    fn set_marked(&mut self, name: String, set: bool) {
        self.marked_size.take();
        if set {
            self.marked.insert(name);
        } else {
            self.marked.remove(&name);
        }
    }

    pub fn toggle_mark(&mut self, row: usize) {
        if let Some(Row::Entry(entry)) = self.row(row) {
            let set = !self.is_marked(&entry.name);
            self.mark_rows(row..row + 1, set);
        }
    }

    pub fn mark_all(&mut self) {
        let names = self.shown().map(|entry| entry.name.clone()).collect();
        self.set_marks(names);
    }

    pub fn unmark_all(&mut self) {
        self.set_marks(HashSet::new());
    }

    pub fn invert_marks(&mut self) {
        let names = self.shown().map(|entry| &entry.name);
        let names = names.filter(|name| !self.marked.contains(*name));
        self.set_marks(names.cloned().collect());
    }

    pub fn mark_pattern(&mut self, pattern: &Pattern, set: bool) {
        let names: Vec<_> = self
            .shown()
            .filter(|entry| pattern.matches(&entry.name))
            .map(|entry| entry.name.clone())
            .collect();
        for name in names {
            self.set_marked(name, set);
        }
    }

    pub fn set_marks(&mut self, names: HashSet<String>) {
        self.marked = names;
        self.marked_size.take();
    }

    /// What the next operation is about: the marked items or else the one under
    /// the cursor.
    pub fn chosen(&self) -> Vec<&Entry> {
        if self.marked.is_empty() {
            return self.current().into_iter().collect();
        }
        // Marked items stay chosen when a filter hides them.
        self.entries
            .iter()
            .filter(|entry| self.marked.contains(&entry.name))
            .collect()
    }

    pub fn chosen_paths(&self) -> Vec<VPath> {
        self.chosen()
            .into_iter()
            .map(|entry| self.location.path.child(&entry.name))
            .collect()
    }

    /// Size of an item, if it is known.
    pub fn size_of(&self, entry: &Entry) -> Option<u64> {
        if entry.kind.is_dir_like() {
            self.folder_sizes.get(&entry.name).copied()
        } else {
            Some(entry.size)
        }
    }

    pub fn marked_size(&self) -> u64 {
        *self.marked_size.get_or_init(|| {
            self.entries
                .iter()
                .filter(|entry| self.marked.contains(&entry.name))
                .filter_map(|entry| self.size_of(entry))
                .sum()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::LocalFs;
    use std::{fs, path::Path};

    fn arrive(tab: &mut Tab) -> Arrival {
        for _ in 0..1000 {
            if let Some(arrival) = tab.poll() {
                return arrival;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("nothing loaded");
    }

    fn open(folder: &Path) -> Tab {
        let location = Location::new(Arc::new(LocalFs), LocalFs::from_native(folder));
        let mut tab = Tab::new(location, false, &Context::default());
        assert!(matches!(arrive(&mut tab), Arrival::Loaded));
        tab
    }

    fn names(tab: &Tab) -> Vec<&str> {
        tab.shown().map(|entry| entry.name.as_str()).collect()
    }

    fn sample() -> (tempfile::TempDir, Tab) {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("sub/inner")).unwrap();
        for name in ["a.txt", "b.jpg", "c.txt"] {
            fs::write(folder.path().join(name), name).unwrap();
        }
        let mut hidden = fs::File::options();
        hidden.write(true).create(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::attributes(&mut hidden, 2);
        hidden.open(folder.path().join(".hidden")).unwrap();
        let tab = open(folder.path());
        (folder, tab)
    }

    #[test]
    fn a_file_system_is_let_go() {
        let folder = tempfile::tempdir().unwrap();
        let context = Context::default();
        let home = crate::pane::local(LocalFs::from_native(folder.path()));
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        let mut tab = Tab::new(home.child("sub"), false, &context);
        arrive(&mut tab);
        let server: Arc<dyn Vfs> = Arc::new(LocalFs);
        for path in [home.path.clone(), home.path.child("sub")] {
            let place = Location::new(server.clone(), path);
            tab.go(place, None, &context);
            arrive(&mut tab);
        }
        tab.go_up(&context);
        assert!(Arc::strong_count(&server) > 1);
        tab.forget(&server, home.clone(), &context);
        arrive(&mut tab);
        assert_eq!(Arc::strong_count(&server), 1);
        assert_eq!(names(&tab), ["sub"]);
        assert!(tab.can_go_back() && !tab.can_go_forward());
        tab.back(&context);
        arrive(&mut tab);
        assert_eq!(tab.location.path, home.path.child("sub"));
        // Nothing changes for a tab that was never there.
        tab.forget(&server, home, &context);
        assert!(!tab.is_loading() && tab.can_go_forward());
    }

    #[test]
    fn history_remembers_the_cursor() {
        let (_folder, mut tab) = sample();
        let context = Context::default();
        let start = tab.location.clone();
        tab.select("sub");
        tab.go(start.child("sub"), None, &context);
        arrive(&mut tab);
        assert_eq!(names(&tab), ["inner"]);
        assert!(tab.can_go_back() && !tab.can_go_forward());

        tab.back(&context);
        arrive(&mut tab);
        assert!(tab.location == start);
        assert_eq!(tab.current().unwrap().name, "sub");
        assert!(!tab.can_go_back() && tab.can_go_forward());

        tab.forward(&context);
        arrive(&mut tab);
        tab.go_up(&context);
        arrive(&mut tab);
        assert!(tab.location == start);
        assert_eq!(tab.current().unwrap().name, "sub");
        assert!(!tab.can_go_forward(), "a new way replaces the old one");
    }

    #[test]
    fn a_reload_keeps_cursor_and_marks() {
        let (folder, mut tab) = sample();
        let context = Context::default();
        tab.select("b.jpg");
        tab.mark_all();
        fs::remove_file(folder.path().join("a.txt")).unwrap();
        fs::write(folder.path().join("0.txt"), "").unwrap();
        tab.reload(&context);
        arrive(&mut tab);
        assert_eq!(names(&tab), ["sub", "0.txt", "b.jpg", "c.txt"]);
        assert_eq!(tab.current().unwrap().name, "b.jpg");
        assert_eq!(tab.marked_count(), 3);

        fs::remove_file(folder.path().join("b.jpg")).unwrap();
        tab.reload(&context);
        arrive(&mut tab);
        assert_eq!(tab.current().unwrap().name, "c.txt", "same height");
    }

    #[test]
    fn filters_hide_rows() {
        let (_folder, mut tab) = sample();
        assert_eq!(names(&tab), ["sub", "a.txt", "b.jpg", "c.txt"]);
        tab.set_show_hidden(true);
        assert_eq!(names(&tab), ["sub", ".hidden", "a.txt", "b.jpg", "c.txt"]);
        tab.set_filter("*.txt".into());
        assert_eq!(names(&tab), ["a.txt", "c.txt"]);
        assert_eq!(tab.current().unwrap().name, "a.txt");
        tab.set_filter("C".into());
        assert_eq!(names(&tab), ["c.txt"]);
    }

    #[test]
    fn marks_follow_the_cursor() {
        let (_folder, mut tab) = sample();
        assert_eq!(tab.row(0), Some(Row::Parent));
        assert!(tab.chosen().is_empty());
        tab.move_cursor(1, false);
        tab.move_cursor(3, true);
        let chosen: Vec<_> = tab.chosen().iter().map(|e| e.name.clone()).collect();
        assert_eq!(chosen, ["sub", "a.txt"]);
        tab.move_cursor(1, true);
        assert_eq!(tab.marked_count(), 3, "b.jpg was not marked");
        tab.invert_marks();
        assert_eq!(tab.chosen()[0].name, "c.txt");
        tab.mark_pattern(&Pattern::new("*.jpg"), true);
        assert_eq!(tab.marked_size(), 10);
        tab.unmark_all();
        tab.move_cursor(usize::MAX, false);
        assert_eq!(tab.chosen()[0].name, "c.txt");
    }

    #[test]
    fn marks_do_not_move_to_another_file_system() {
        let (_folder, mut tab) = sample();
        tab.mark_all();
        assert_eq!(tab.marked_count(), 4);
        // The home folder has files with the same names.
        let server = tab.location.fs.clone();
        let home = crate::pane::local(tab.location.path.clone());
        tab.forget(&server, home, &Context::default());
        arrive(&mut tab);
        assert_eq!(names(&tab).len(), 4);
        assert_eq!(tab.marked_count(), 0);
    }

    #[test]
    fn the_size_of_marked_items_is_always_right() {
        let (folder, mut tab) = sample();
        assert_eq!(tab.marked_size(), 0);
        tab.mark_all();
        assert_eq!(tab.marked_size(), 15);
        tab.set_folder_size("sub".into(), 100);
        assert_eq!(tab.marked_size(), 115);
        tab.toggle_mark(tab.find("a.txt").unwrap());
        assert_eq!(tab.marked_size(), 110);
        tab.invert_marks();
        assert_eq!(tab.marked_size(), 5);
        fs::write(folder.path().join("a.txt"), "longer than before").unwrap();
        tab.reload(&Context::default());
        arrive(&mut tab);
        assert_eq!(tab.marked_size(), 18);
        tab.unmark_all();
        assert_eq!(tab.marked_size(), 0);
    }

    #[test]
    fn a_lost_folder_leads_to_its_parent() {
        let (folder, mut tab) = sample();
        let context = Context::default();
        tab.go(tab.location.child("sub"), None, &context);
        arrive(&mut tab);
        fs::remove_dir_all(folder.path().join("sub")).unwrap();
        tab.reload(&context);
        let Arrival::Failed(location, error) = arrive(&mut tab) else {
            panic!("the folder is gone");
        };
        let refuge = tab.refuge(&location, &error).unwrap();
        assert_eq!(refuge.path, LocalFs::from_native(folder.path()));
        // Somewhere else, the user stays where they are.
        let elsewhere = location.child("nowhere");
        assert!(tab.refuge(&elsewhere, &error).is_none());
    }
}
