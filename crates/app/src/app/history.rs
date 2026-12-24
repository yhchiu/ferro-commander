//! Remembering where the user has been, and going there again.

use super::*;
use crate::ui::history::History;

impl App {
    pub(super) fn visited(&mut self, place: &Location, is_file: bool) {
        let mut visit = Visit::new(place, is_file);
        if !visit.server.is_empty() {
            let is_on = |session: &&Session| session.fs.label() == visit.server;
            let session = self.network.sessions.iter().find(is_on);
            visit.site = session.map(|session| session.site.id);
        }
        self.visits.add(visit);
        self.is_history_new = true;
    }

    pub(super) fn open_history(&mut self) {
        // Nobody wants to go where they are.
        let here = Visit::new(&self.tab().location, false);
        let is_other = |visit: &&Visit| (&visit.path, &visit.server) != (&here.path, &here.server);
        let visits = self.visits.list.iter().filter(is_other).cloned();
        let history = History::new(visits.collect(), self.settings.keep_history);
        self.open_dialog(Dialog::History(history));
    }

    /// Shows a folder again, or the folder with a file.
    pub(super) fn revisit(&mut self, visit: Visit) {
        let side = self.active;
        let (path, select) = visit.folder();
        let to = match visit.server.as_str() {
            "" => pane::local(path),
            server => {
                let address = format!("{server}{path}");
                if let Some(to) = self.network.find(&address) {
                    to
                } else if let Some(site) = self.network.site(visit.site) {
                    let manifest = self.network.plugin(&site.plugin);
                    let manifest = manifest.map(|plugin| plugin.manifest.clone());
                    let mut form = ConnectForm::quick(site, manifest.as_ref());
                    form.go_to = Some((path, select));
                    return self.open_connect(form);
                } else {
                    return self.act(Act::GoToText(side, address));
                }
            }
        };
        let to = match visit.is_in_archive {
            true => self.archives.enclosed(&to).unwrap_or(to),
            false => to,
        };
        self.panes[side].go(to, select, &self.context);
    }

    pub(super) fn save_history(&mut self) {
        if !std::mem::take(&mut self.is_history_new) {
            return;
        }
        let result = match self.settings.keep_history {
            true => self.storage.save(HISTORY, &self.visits),
            false => self.storage.save(HISTORY, &Visits::default()),
        };
        // Nobody waits for this, and most of it is not worth a notice.
        if let Err(error) = result {
            log::warn!("cannot save the history: {error}");
        }
    }
}
