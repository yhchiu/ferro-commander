//! Keeping both panes in folders with the same names.

use super::*;

/// Both panes began somewhere, and are at the same place below that since then.
pub(super) struct Together {
    /// The tabs that this is about.
    tabs: [u64; 2],
    bases: [Location; 2],
    /// Where the panes were the last time.
    seen: [Location; 2],
    /// Where a pane was sent, so that it does not lead the other one.
    sent: [Option<Location>; 2],
}

enum Way {
    To(Location),
    /// There cannot be such a folder.
    Nowhere,
    /// The user went to something else, which has no counterpart.
    Elsewhere,
}

impl Together {
    fn new(panes: &[Pane; 2]) -> Self {
        let places = [0, 1].map(|side| panes[side].tab().location.clone());
        Self {
            tabs: tabs(panes),
            bases: places.clone(),
            seen: places,
            sent: [None, None],
        }
    }

    /// Finds out where the other pane belongs when this one is at `to`.
    fn way(&mut self, side: usize, to: &Location) -> Way {
        let (own, other) = (&self.bases[side], &self.bases[1 - side]);
        if Location::new(own.fs.clone(), to.path.clone()) != *to {
            return Way::Elsewhere;
        }
        if let Some(inside) = to.path.relative_to(&own.path) {
            let names = inside.split('/').filter(|name| !name.is_empty());
            return Way::To(names.fold(other.clone(), |folder, name| folder.child(name)));
        }
        if !own.path.starts_with(&to.path) {
            return Way::Elsewhere;
        }
        // Both go up by the same number of folders, and begin there from now on.
        let (mut own, mut path) = (own.path.clone(), other.path.clone());
        while own != to.path {
            let (Some(above), Some(other)) = (own.parent(), path.parent()) else {
                return Way::Nowhere;
            };
            (own, path) = (above, other);
        }
        let other = Location::new(other.fs.clone(), path);
        self.bases[side] = to.clone();
        self.bases[1 - side] = other.clone();
        Way::To(other)
    }
}

fn tabs(panes: &[Pane; 2]) -> [u64; 2] {
    [0, 1].map(|side| panes[side].tab().id)
}

impl App {
    pub(super) fn is_together(&self) -> bool {
        self.together.is_some()
    }

    pub(super) fn toggle_together(&mut self) {
        self.together = match self.together {
            Some(_) => None,
            None => Some(Together::new(&self.panes)),
        };
    }

    /// Sends a pane after the other one if the user went to another folder there.
    pub(super) fn keep_together(&mut self) {
        let Some(mut together) = self.together.take() else {
            return;
        };
        if together.tabs != tabs(&self.panes) {
            self.together = Some(Together::new(&self.panes));
            return;
        }
        for side in [self.active, 1 - self.active] {
            let tab = self.panes[side].tab();
            if tab.location == together.seen[side] {
                if !tab.is_loading() {
                    together.sent[side] = None;
                }
                continue;
            }
            let here = tab.location.clone();
            together.seen[side] = here.clone();
            if together.sent[side].take().as_ref() == Some(&here) {
                continue;
            }
            let pane = &mut self.panes[1 - side];
            match together.way(side, &here) {
                Way::To(place) if place == pane.tab().location => pane.tab_mut().stop_going(),
                Way::To(place) => {
                    // On the way up, the cursor belongs on the folder that it leaves.
                    let left = pane.tab().location.path.relative_to(&place.path);
                    let left = left.and_then(|left| left.split('/').next());
                    let left = left.filter(|name| !name.is_empty()).map(str::to_owned);
                    pane.go(place.clone(), left, &self.context);
                    together.seen[1 - side] = pane.tab().location.clone();
                    together.sent[1 - side] = Some(place);
                    // It is a new one if the old one has to stay in its folder.
                    together.tabs = tabs(&self.panes);
                }
                Way::Nowhere => return self.part(&here, None),
                Way::Elsewhere => {
                    self.together = Some(Together::new(&self.panes));
                    return;
                }
            }
        }
        self.together = Some(together);
    }

    /// Stops if a pane could not go to where it was sent. Returns whether this was so.
    pub(super) fn cannot_follow(
        &mut self,
        side: usize,
        index: usize,
        to: &Location,
        error: &VfsError,
    ) -> bool {
        let is_sent = |together: &Together| together.sent[side].as_ref() == Some(to);
        let is_shown = index == self.panes[side].active;
        if !is_shown || !self.together.as_ref().is_some_and(is_sent) {
            return false;
        }
        self.together = None;
        self.part(to, Some(error));
        self.panes[side].tab().is_loaded
    }

    /// Tells that the panes go different ways from now on.
    fn part(&mut self, to: &Location, error: Option<&VfsError>) {
        let is_missing =
            |error: &VfsError| matches!(error.kind, ErrorKind::NotFound | ErrorKind::NotADirectory);
        let (name, note) = (to.path.name().unwrap_or("/"), t().no_longer_together);
        let (title, text) = match error.filter(|error| !is_missing(error)) {
            None => {
                let name = ferro_vfs::names::display(name);
                (fill(t().not_on_other_side, &[&name]), note.to_owned())
            }
            Some(error) => {
                let title = fill(t().cannot_open, &[&format::location(to)]);
                (title, format!("{}\n{note}", format::error(error)))
            }
        };
        self.toasts.bad(title, text);
    }
}
