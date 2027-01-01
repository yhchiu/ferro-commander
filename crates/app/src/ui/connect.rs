//! The form for connecting to a server. Plugins say what it asks for.

use super::{
    complaint,
    dialogs::{Leave, buttons, field, is_confirmed, plain_buttons, window},
    note, primary_button,
    question::{QuestionForm, Reply, input, to_compare},
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    network::{Connected, Connecting, Network, Secret, Session, Site},
    questions::Waiting,
};
use egui::{CollapsingHeader, Context, Id, RichText, Spinner, Ui, vec2};
use ferro_plugin::{Field, FieldKind, Manifest, keys};
use ferro_vfs::{ErrorKind, VPath, VfsError};

pub struct ConnectForm {
    site: Site,
    secret: Secret,
    /// The secret as it is in the keyring is unknown until it is used.
    is_secret_typed: bool,
    is_saved: bool,
    save: bool,
    keep_secret: bool,
    /// How the site was when the form was opened.
    original: Site,
    /// Connect without waiting for the user.
    is_quick: bool,
    /// Where to go then, and what to look for there. `None` for the usual folder.
    pub go_to: Option<(VPath, Option<String>)>,
    /// Whether the field that needs attention shall get the keyboard.
    wants_keyboard: bool,
    work: Option<Connecting>,
    /// What the plugin wants to know before it goes on.
    asked: Option<QuestionForm>,
    /// What has to happen in the browser before that.
    waiting: Option<Waiting>,
    /// Passwords that were asked for.
    answered: Secret,
    error: Option<VfsError>,
}

enum Step {
    Connect,
    Trust,
    Answer,
    Browse,
    Save,
    Leave,
}

impl Leave for Step {
    fn leave() -> Option<Self> {
        Some(Self::Leave)
    }
}

/// Whether people are expected to type a password.
fn has_password(manifest: &Manifest) -> bool {
    let mut fields = manifest.fields.iter().filter(|field| !field.advanced);
    fields.any(|field| field.kind == FieldKind::Password)
}

/// Whether there is nothing to type. Then there is not much use in a connection without
/// the login.
fn only_logs_in(manifest: &Manifest) -> bool {
    manifest.keeps_login && !has_password(manifest)
}

/// How to ask whether the keyring shall have the secret, if there can be one.
fn to_keep(manifest: &Manifest) -> Option<&'static str> {
    match (has_password(manifest), manifest.keeps_login) {
        (true, _) => Some(t().keep_password),
        (false, true) => Some(t().keep_login),
        (false, false) => None,
    }
}

impl ConnectForm {
    /// A form for a server that is not known yet.
    pub fn new(site: Site, secret: Secret) -> Self {
        Self {
            original: site.clone(),
            site,
            is_secret_typed: !secret.is_empty(),
            secret,
            is_saved: false,
            save: true,
            keep_secret: false,
            is_quick: false,
            go_to: None,
            wants_keyboard: true,
            work: None,
            asked: None,
            waiting: None,
            answered: Secret::new(),
            error: None,
        }
    }

    pub fn edit(site: Site) -> Self {
        Self {
            keep_secret: site.has_secret,
            is_saved: true,
            ..Self::new(site, Secret::new())
        }
    }

    /// Connects at once if nothing is missing.
    pub fn quick(site: Site, manifest: Option<&Manifest>) -> Self {
        let needs_password =
            manifest.is_some_and(|manifest| has_password(manifest) && !manifest.asks_for_password);
        let user = site.values.get(keys::USER).map_or("", String::as_str);
        let is_quick = site.has_secret || !needs_password || user.trim().is_empty();
        Self {
            is_quick,
            ..Self::edit(site)
        }
    }

    pub fn is_idle(&self) -> bool {
        self.work.is_none() || self.asked.is_some() || self.waiting.is_some()
    }

    /// Draws the form. Returns whether it stays.
    pub fn show(
        &mut self,
        context: &Context,
        id: Id,
        is_new: bool,
        network: &Network,
        acts: &mut Vec<Act>,
    ) -> bool {
        if self.asked.is_none()
            && let Some(asked) = self.work.as_ref().and_then(Connecting::question)
        {
            self.asked = Some(QuestionForm::new(asked));
        }
        if self.waiting.as_ref().is_some_and(Waiting::is_over) {
            self.waiting = None;
        }
        if let Some(waiting) = self.work.as_ref().and_then(Connecting::page) {
            acts.push(Act::Browse(waiting.page.address.clone()));
            self.waiting = Some(waiting);
        }
        if let Some(result) = self.work.as_ref().and_then(Connecting::poll)
            && let Some(work) = self.work.take()
        {
            (self.asked, self.waiting) = (None, None);
            match result {
                Ok(connected) => {
                    self.done(connected, acts);
                    return false;
                }
                Err(error) => {
                    let answered = std::mem::take(&mut self.answered);
                    if !self.uses_kept_secret() {
                        // The plugin may have got further than ever before.
                        work.keeping.add(&answered);
                        let secret = work.keeping.secret();
                        self.is_secret_typed |= secret != self.secret;
                        self.secret = secret;
                    }
                    self.error = Some(error);
                    self.wants_keyboard = true;
                }
            }
        }
        if is_new && !self.is_saved {
            let plugin = network.plugin(&self.site.plugin);
            self.keep_secret = plugin.is_some_and(|plugin| only_logs_in(&plugin.manifest));
        }
        if is_new && self.is_quick {
            self.start(network, context);
        }

        let title = if let Some(asked) = &self.asked {
            asked.title().to_owned()
        } else if let Some(waiting) = &self.waiting {
            waiting.page.title.get(t().code).to_owned()
        } else if self.work.is_some() {
            fill(t().connecting_to, &[&network.title(&self.site)])
        } else {
            t().connect_title.to_owned()
        };
        let step = window(context, id, 460.0, &title, |ui| {
            if self.asked.is_some() {
                return self.question(ui, id, network);
            }
            if self.waiting.is_some() {
                return self.browser(ui, network);
            }
            let is_busy = self.work.is_some();
            ui.add_enabled_ui(!is_busy, |ui| self.fields(ui, id, network))
                .inner
                .or(self.footer(ui, is_busy))
        });
        match step {
            Some(Step::Connect) => self.start(network, context),
            Some(Step::Answer) => self.answer(network),
            Some(Step::Browse) => {
                let page = self.waiting.as_ref().map(|waiting| &waiting.page);
                acts.extend(page.map(|page| Act::Browse(page.address.clone())));
            }
            Some(Step::Trust) => {
                let fingerprint = self.error.take().and_then(|error| error.detail);
                let key = keys::TRUSTED_CERTIFICATE.to_owned();
                self.site
                    .values
                    .insert(key, fingerprint.unwrap_or_default());
                self.start(network, context);
            }
            Some(Step::Save) => {
                self.site.values.retain(|_, value| !value.trim().is_empty());
                let plugin = network.plugin(&self.site.plugin);
                let can_come = plugin.is_some_and(|plugin| plugin.manifest.keeps_login);
                self.site.has_secret = self.keep_secret && (self.has_secret() || can_come);
                let secret = self.is_secret_typed.then(|| self.secret.clone());
                acts.push(Act::SaveSite(self.site.clone(), secret));
                return false;
            }
            // The connection may still be made, but nobody will see it.
            Some(Step::Leave) => return false,
            None => {}
        }
        true
    }

    /// Whether there is a secret, typed or kept.
    fn has_secret(&self) -> bool {
        self.is_secret_typed || self.original.has_secret
    }

    /// Whether the secret in the keyring is the one to connect with.
    fn uses_kept_secret(&self) -> bool {
        self.site.has_secret && !self.is_secret_typed
    }

    fn done(&mut self, connected: Connected, acts: &mut Vec<Act>) {
        let Connected { fs, keeping } = connected;
        keeping.add(&std::mem::take(&mut self.answered));
        // It may have changed because of answers.
        let mut site = self.site.clone();
        site.has_secret = self.keep_secret && (self.has_secret() || !keeping.is_empty());
        let is_secret_new = site.has_secret && keeping.is_new();
        let is_new = !self.is_saved || site != self.original || is_secret_new;
        let session = Session {
            site: site.clone(),
            fs,
            keeping,
        };
        acts.push(Act::Connected(session, self.go_to.take()));
        if self.save && is_new {
            acts.push(Act::SaveSite(site, None));
        }
    }

    fn start(&mut self, network: &Network, context: &Context) {
        self.site.values.retain(|_, value| !value.trim().is_empty());
        let host = self.site.values.get(keys::HOST).cloned();
        let plugin = Some(self.site.plugin.as_str());
        if let Some((site, secret)) = host.and_then(|host| network.parse(&host, plugin)) {
            // A whole address was pasted into the field for the server.
            self.site.plugin = site.plugin;
            self.site.values.extend(site.values);
            if !secret.is_empty() {
                self.secret = secret;
                self.is_secret_typed = true;
            }
        }
        let secret = (!self.uses_kept_secret()).then(|| self.secret.clone());
        self.error = None;
        self.answered.clear();
        self.work = network.connect(&self.site, secret, context);
        if self.work.is_none() {
            let message = fill(t().no_plugin, &[&self.site.plugin]);
            self.error = Some(VfsError::other(message));
        }
    }

    /// Draws the question of the plugin.
    fn question(&mut self, ui: &mut Ui, id: Id, network: &Network) -> Option<Step> {
        let plugin = network.plugin(&self.site.plugin);
        let is_kept = |field: &Field| {
            let mut known = plugin.iter().flat_map(|plugin| &plugin.manifest.fields);
            field.kind == FieldKind::Password && known.any(|known| known.key == field.key)
        };
        let asked = self.asked.as_mut()?;
        let can_keep = self.save && asked.question().fields.iter().any(is_kept);
        let text = plugin.and_then(|plugin| to_keep(&plugin.manifest));
        let reply = asked.contents(ui, id, |ui| {
            if let Some(text) = text.filter(|_| can_keep) {
                ui.checkbox(&mut self.keep_secret, text);
            }
        });
        reply.map(|reply| match reply {
            Reply::Answer => Step::Answer,
            Reply::Leave => Step::Leave,
        })
    }

    /// Says that something has to happen in the browser.
    fn browser(&mut self, ui: &mut Ui, network: &Network) -> Option<Step> {
        let page = &self.waiting.as_ref()?.page;
        let text = page.text.get(t().code);
        if !text.is_empty() {
            ui.label(text);
        }
        ui.horizontal(|ui| {
            ui.add(Spinner::new().size(14.0));
            ui.label(t().waiting_for_browser);
        });
        note(ui, t().page_note);
        if self.save
            && let Some(plugin) = network.plugin(&self.site.plugin)
            && let Some(text) = to_keep(&plugin.manifest)
        {
            ui.checkbox(&mut self.keep_secret, text);
        }
        plain_buttons(ui, |ui| {
            let mut step = None;
            if ui.button(t().cancel).clicked() {
                step = Some(Step::Leave);
            }
            if ui.button(t().open_page_again).clicked() {
                step = Some(Step::Browse);
            }
            if ui.button(t().copy_address).clicked() {
                ui.ctx().copy_text(page.address.clone());
            }
            step
        })
    }

    /// Lets the plugin go on, and keeps what is part of the form.
    fn answer(&mut self, network: &Network) {
        let Some(mut asked) = self.asked.take() else {
            return;
        };
        let values = asked.values();
        self.site.values.extend(asked.question().remember.clone());
        let plugin = network.plugin(&self.site.plugin);
        for field in plugin.iter().flat_map(|plugin| &plugin.manifest.fields) {
            let Some(value) = values.get(&field.key) else {
                continue;
            };
            let kept = if field.kind == FieldKind::Password {
                &mut self.answered
            } else {
                &mut self.site.values
            };
            kept.insert(field.key.clone(), value.clone());
        }
        asked.answer();
    }

    /// Key of the field that needs attention.
    fn first_field(&self, manifest: &Manifest) -> Option<String> {
        let is_refused = self.error.as_ref().map(|error| error.kind) == Some(ErrorKind::AuthFailed);
        let is_wanted = |field: &&Field| match field.kind {
            FieldKind::Password if is_refused => true,
            FieldKind::Password => self.is_empty(field) && !self.site.has_secret,
            FieldKind::Text => !is_refused && self.is_empty(field),
            _ => false,
        };
        let mut fields = manifest.fields.iter().filter(|field| !field.advanced);
        let first = manifest.fields.first();
        let field = fields.find(is_wanted).or(first);
        field.map(|field| field.key.clone())
    }

    fn fields(&mut self, ui: &mut Ui, id: Id, network: &Network) -> Option<Step> {
        if !self.is_saved && network.plugins.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for plugin in &network.plugins {
                    let manifest = &plugin.manifest;
                    let is_chosen = manifest.id == self.site.plugin;
                    let name = manifest.name.get(t().code);
                    if ui.selectable_label(is_chosen, name).clicked() && !is_chosen {
                        self.choose(manifest);
                    }
                }
            });
        }
        let Some(plugin) = network.plugin(&self.site.plugin) else {
            complaint(ui, &fill(t().no_plugin, &[&self.site.plugin]));
            return None;
        };
        let manifest = &plugin.manifest;
        let mut submitted = false;
        let is_wanted = self.work.is_none() && std::mem::take(&mut self.wants_keyboard);
        let first = self.first_field(manifest).filter(|_| is_wanted);
        let focus = |field: &Field| first.as_ref() == Some(&field.key);
        let (simple, advanced): (Vec<_>, Vec<_>) =
            manifest.fields.iter().partition(|field| !field.advanced);

        let mut simple = simple.into_iter().peekable();
        while let Some(field) = simple.next() {
            // A port belongs next to its server.
            let number = simple.next_if(|next| next.kind == FieldKind::Number);
            let Some(number) = number else {
                submitted |= self.field(ui, id, field, focus(field));
                continue;
            };
            ui.horizontal_top(|ui| {
                let height = 48.0;
                let width = ui.available_width() - 110.0;
                ui.allocate_ui(vec2(width, height), |ui| {
                    ui.vertical(|ui| submitted |= self.field(ui, id, field, focus(field)));
                });
                ui.vertical(|ui| submitted |= self.field(ui, id, number, false));
            });
        }
        let has_proxy = network.proxy.is_on() || self.site.without_proxy;
        let has_proxy = has_proxy && manifest.uses_proxy;
        if !advanced.is_empty() || has_proxy {
            let title = RichText::new(t().more_options).size(12.5);
            CollapsingHeader::new(title)
                .id_salt(id.with("more"))
                .show_unindented(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    for field in advanced {
                        submitted |= self.field(ui, id, field, false);
                    }
                    if has_proxy {
                        ui.checkbox(&mut self.site.without_proxy, t().without_proxy);
                    }
                });
        }
        ui.add_space(2.0);
        if !self.is_saved {
            ui.checkbox(&mut self.save, t().save_connection);
        }
        if self.save {
            let name_id = id.with("site-name");
            submitted |= field(ui, name_id, t().site_name, &mut self.site.name, false, None);
            if let Some(text) = to_keep(manifest) {
                ui.checkbox(&mut self.keep_secret, text);
            }
        }
        (submitted || is_confirmed(ui)).then_some(Step::Connect)
    }

    fn is_empty(&self, field: &Field) -> bool {
        let values = if field.kind == FieldKind::Password {
            &self.secret
        } else {
            &self.site.values
        };
        values.get(&field.key).is_none_or(|value| value.is_empty())
    }

    /// Goes to another plugin and takes along what both know.
    fn choose(&mut self, manifest: &Manifest) {
        let mut site = Site::new(manifest);
        for field in &manifest.fields {
            let is_common = [keys::HOST, keys::USER].contains(&field.key.as_str());
            if let Some(value) = self.site.values.get(&field.key).filter(|_| is_common) {
                site.values.insert(field.key.clone(), value.clone());
            }
        }
        site.name = std::mem::take(&mut self.site.name);
        site.without_proxy = self.site.without_proxy;
        self.keep_secret = only_logs_in(manifest);
        self.site = site;
        self.error = None;
        self.wants_keyboard = true;
    }

    /// Draws a field. Returns whether Enter was pressed in it.
    fn field(&mut self, ui: &mut Ui, id: Id, field: &Field, take_keyboard: bool) -> bool {
        let id = id.with(&field.key);
        if field.kind == FieldKind::Password {
            let hint = if self.uses_kept_secret() {
                t().kept_password
            } else {
                ""
            };
            let text = self.secret.entry(field.key.clone()).or_default();
            let before = text.clone();
            let submitted = input(ui, id, field, text, hint, take_keyboard);
            self.is_secret_typed |= *text != before;
            return submitted;
        }
        let value = self.site.values.entry(field.key.clone()).or_default();
        let before = value.clone();
        let submitted = input(ui, id, field, value, "", take_keyboard);
        if field.key == keys::HOST && *value != before {
            // Another server must be judged anew.
            self.site.values.remove(keys::TRUSTED_CERTIFICATE);
        }
        submitted
    }

    fn footer(&mut self, ui: &mut Ui, is_busy: bool) -> Option<Step> {
        let untrusted = self
            .error
            .as_ref()
            .filter(|error| error.kind == ErrorKind::UntrustedCertificate)
            .and_then(|error| error.detail.clone());
        match &self.error {
            Some(error) if untrusted.is_some() => {
                complaint(ui, t().err_certificate);
                note(ui, &error.message);
            }
            Some(error) => complaint(ui, &format::error(error)),
            None => {}
        }
        if let Some(fingerprint) = &untrusted {
            to_compare(ui, Some(t().fingerprint_note), fingerprint);
        }
        buttons(ui, |ui| {
            let mut step = None;
            if is_busy {
                ui.spinner();
            } else if untrusted.is_some() {
                if primary_button(ui, t().trust, true).clicked() {
                    step = Some(Step::Trust);
                }
            } else if primary_button(ui, t().connect, false).clicked() {
                step = Some(Step::Connect);
            }
            if !is_busy && self.is_saved && ui.button(t().save).clicked() {
                step = Some(Step::Save);
            }
            if ui.button(t().cancel).clicked() {
                step = Some(Step::Leave);
            }
            step
        })
    }
}

/// Asks before a saved server is removed.
pub fn forget(context: &Context, id: Id, site: &Site, title: &str, acts: &mut Vec<Act>) -> bool {
    let step = window(context, id, 420.0, title, |ui| {
        buttons(ui, |ui| {
            if primary_button(ui, t().remove, true).clicked() {
                Some(Step::Save)
            } else if ui.button(t().cancel).clicked() {
                Some(Step::Leave)
            } else {
                None
            }
        })
    });
    if matches!(step, Some(Step::Save)) {
        acts.push(Act::ForgetSite(site.id));
    }
    step.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_plugin::Text;

    #[test]
    fn logins_are_kept_unless_there_is_a_password() {
        let password = Field::new(keys::PASSWORD, Text::default(), FieldKind::Password);
        let manifest = |fields: &[Field], keeps_login| Manifest {
            fields: fields.to_vec(),
            keeps_login,
            ..Manifest::default()
        };
        let [none, password] = [vec![], vec![password]];
        assert!(only_logs_in(&manifest(&none, true)));
        assert!(!only_logs_in(&manifest(&password, true)));
        // Few people have one for this.
        let rare = [password[0].clone().advanced()];
        assert!(only_logs_in(&manifest(&rare, true)));
        assert_eq!(to_keep(&manifest(&none, false)), None);
        assert_eq!(to_keep(&manifest(&none, true)), Some(t().keep_login));
        assert_eq!(to_keep(&manifest(&password, true)), Some(t().keep_password));
    }
}
