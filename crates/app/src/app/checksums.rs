//! Checksums of the chosen files.

use super::*;
use crate::ui::{
    checksum::{ProofForm, SumForm},
    report::Report,
};
use ferro_core::{
    checksum::{self, is_list},
    jobs::{Proof, Save},
};

impl App {
    /// Asks which checksums to calculate.
    pub(super) fn ask_sums(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let (folder, items) = (tab.location.clone(), tab.chosen_paths());
        if items.is_empty() {
            return self
                .toasts
                .bad(t().no_file_chosen.to_owned(), String::new());
        }
        let has_folder = tab.chosen().iter().any(|item| item.kind.is_dir_like());
        let name = match &items[..] {
            [item] => item.name().map(str::to_owned),
            _ => folder.above().map(|(_, name)| name),
        };
        let name = name.unwrap_or_else(|| t().sums_name.to_owned());
        let form = SumForm::new(folder, items, has_folder, &name);
        self.open_dialog(Dialog::Sum(form));
    }

    /// Compares files with the checksums in the chosen lists, or asks for the one that the
    /// chosen file should have.
    pub(super) fn verify(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let files = tab
            .chosen()
            .into_iter()
            .filter(|item| !item.kind.is_dir_like());
        let files: Vec<_> = files.map(|item| tab.place(item)).collect();
        let is_list = |file: &&Location| file.path.name().is_some_and(is_list);
        let lists: Vec<_> = files.iter().filter(is_list).cloned().collect();
        if !lists.is_empty() {
            let proofs = lists.into_iter().map(Proof::List).collect();
            return self
                .jobs
                .start(Action::Verify(proofs), Then::Nothing, &self.context);
        }
        match <[Location; 1]>::try_from(files) {
            Ok([file]) => self.open_dialog(Dialog::Proof(ProofForm::new(file))),
            Err(_) => {
                let title = t().nothing_to_verify.to_owned();
                self.toasts
                    .bad(title, t().nothing_to_verify_note.to_owned());
            }
        }
    }

    pub(super) fn report_proofs(
        &mut self,
        proofs: &[Proof],
        problems: &[ferro_core::jobs::Problem],
        files: u64,
    ) {
        if !problems.is_empty() {
            let report = Report::of_proofs(proofs, problems);
            return self.open_dialog(Dialog::Report(report));
        }
        self.toasts.good(match proofs {
            [Proof::Value { file, .. }] => {
                let name = ferro_vfs::names::display(file.path.name().unwrap_or_default());
                fill(t().is_as_expected, &[&name])
            }
            _ => fill(t().are_as_expected, &[&files]),
        });
    }

    pub(super) fn report_sums(
        &mut self,
        kind: checksum::Kind,
        save: &Save,
        sums: &[(VPath, String)],
    ) {
        let Some((first, _)) = sums.first() else {
            return;
        };
        let (folder, note) = match save {
            Save::Together(list) => {
                let note = fill(t().sums_saved, &[&format::location(list)]);
                (list.path.parent(), note)
            }
            Save::Apart => (None, t().sums_saved_apart.to_owned()),
            Save::Nowhere => (None, t().sums_not_saved.to_owned()),
        };
        let folder = folder.filter(|folder| first.starts_with(folder));
        let folder = folder
            .or_else(|| first.parent())
            .unwrap_or_else(VPath::root);
        let report = Report::of_sums(kind, &folder, sums, note);
        self.open_dialog(Dialog::Report(report));
    }
}
