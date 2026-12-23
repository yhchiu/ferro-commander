//! The form for connecting to a server. Plugins say what it asks for.

use super::{
    complaint,
    dialogs::{Leave, buttons, field, field_with, is_confirmed, window},
    note, primary_button,
};
use crate::{
    app::Act,
    background::Task,
    format,
    i18n::{fill, t},
    network::{Connected, Network, Secret, Site},
    theme::palette,
};
use egui::{CollapsingHeader, ComboBox, Context, Frame, Id, Margin, RichText, Ui, vec2};
use ferro_plugin::{Field, FieldKind, Manifest, keys};
use ferro_vfs::{ErrorKind, VfsError};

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
    /// Whether the field that needs attention shall get the keyboard.
    wants_keyboard: bool,
    work: Option<Task<Connected>>,
    error: Option<VfsError>,
}

enum Step {
    Connect,
    Trust,
    Save,
    Leave,
}

impl Leave for Step {
    fn leave() -> Option<Self> {
        Some(Self::Leave)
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
            wants_keyboard: true,
            work: None,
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
        let has_password = manifest.is_some_and(|manifest| {
            let mut fields = manifest.fields.iter();
            fields.any(|field| field.kind == FieldKind::Password)
        });
        let user = site.values.get(keys::USER).map_or("", String::as_str);
        let is_quick = site.has_secret || !has_password || user.trim().is_empty();
        Self {
            is_quick,
            ..Self::edit(site)
        }
    }

    pub fn is_idle(&self) -> bool {
        self.work.is_none()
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
        if let Some(result) = self.work.as_ref().and_then(Task::poll) {
            self.work = None;
            match result {
                Ok(connected) => {
                    self.done(connected, acts);
                    return false;
                }
                Err(error) => {
                    self.error = Some(error);
                    self.wants_keyboard = true;
                }
            }
        }
        if is_new && self.is_quick {
            self.start(network, context);
        }

        let title = if self.work.is_some() {
            fill(t().connecting_to, &[&self.site.title()])
        } else {
            t().connect_title.to_owned()
        };
        let step = window(context, id, 460.0, &title, |ui| {
            let is_busy = self.work.is_some();
            ui.add_enabled_ui(!is_busy, |ui| self.fields(ui, id, network))
                .inner
                .or(self.footer(ui, is_busy))
        });
        match step {
            Some(Step::Connect) => self.start(network, context),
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
                self.site.has_secret = self.keep_secret && self.has_secret();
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

    fn done(&mut self, connected: Connected, acts: &mut Vec<Act>) {
        let Connected {
            mut session,
            secret,
        } = connected;
        if self.save {
            session.site.has_secret = self.keep_secret && self.has_secret();
            let is_secret_new = self.is_secret_typed || !self.original.has_secret;
            if !self.is_saved || session.site != self.original || is_secret_new {
                let secret = is_secret_new.then_some(secret);
                acts.push(Act::SaveSite(session.site.clone(), secret));
            }
        }
        acts.push(Act::Connected(session));
    }

    fn start(&mut self, network: &Network, context: &Context) {
        self.site.values.retain(|_, value| !value.trim().is_empty());
        let host = self.site.values.get(keys::HOST).cloned();
        if let Some((site, secret)) = host.and_then(|host| network.parse(&host)) {
            // A whole address was pasted into the field for the server.
            self.site.plugin = site.plugin;
            self.site.values.extend(site.values);
            if !secret.is_empty() {
                self.secret = secret;
                self.is_secret_typed = true;
            }
        }
        let uses_kept = self.site.has_secret && !self.is_secret_typed;
        let secret = (!uses_kept).then(|| self.secret.clone());
        self.error = None;
        self.work = network.connect(&self.site, secret, context);
        if self.work.is_none() {
            let message = fill(t().no_plugin, &[&self.site.plugin]);
            self.error = Some(VfsError::other(message));
        }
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
            ui.horizontal(|ui| {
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
        if !advanced.is_empty() {
            let title = RichText::new(t().more_options).size(12.5);
            CollapsingHeader::new(title)
                .id_salt(id.with("more"))
                .show_unindented(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    for field in advanced {
                        submitted |= self.field(ui, id, field, false);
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
            let mut fields = manifest.fields.iter();
            if fields.any(|field| field.kind == FieldKind::Password) {
                ui.checkbox(&mut self.keep_secret, t().keep_password);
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
        self.site = site;
        self.error = None;
        self.wants_keyboard = true;
    }

    /// Draws a field. Returns whether Enter was pressed in it.
    fn field(&mut self, ui: &mut Ui, id: Id, field: &Field, take_keyboard: bool) -> bool {
        let label = field.label.get(t().code);
        let id = id.with(&field.key);
        if field.kind == FieldKind::Password {
            let text = self.secret.entry(field.key.clone()).or_default();
            let hint = if self.site.has_secret && !self.is_secret_typed {
                t().kept_password
            } else {
                ""
            };
            let before = text.clone();
            let submitted = field_with(ui, id, label, text, take_keyboard, None, |edit| {
                edit.password(true).hint_text(hint)
            });
            self.is_secret_typed |= *text != before;
            return submitted;
        }
        let value = self.site.values.entry(field.key.clone()).or_default();
        match &field.kind {
            FieldKind::Toggle => {
                let mut is_on = value == "true";
                ui.checkbox(&mut is_on, label);
                *value = is_on.to_string();
                false
            }
            FieldKind::Choice { options } => {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    note(ui, label);
                    let chosen = options.iter().find(|option| option.value == *value);
                    let chosen = chosen.map_or("", |option| option.label.get(t().code));
                    ComboBox::from_id_salt(id)
                        .selected_text(chosen)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for option in options {
                                let name = option.label.get(t().code);
                                ui.selectable_value(value, option.value.clone(), name);
                            }
                        });
                });
                false
            }
            FieldKind::Number => {
                let submitted = super::dialogs::field(ui, id, label, value, take_keyboard, None);
                value.retain(|character| character.is_ascii_digit());
                submitted
            }
            _ => {
                let before = value.clone();
                let submitted = super::dialogs::field(ui, id, label, value, take_keyboard, None);
                if field.key == keys::HOST && *value != before {
                    // Another server must be judged anew.
                    self.site.values.remove(keys::TRUSTED_CERTIFICATE);
                }
                submitted
            }
        }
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
            let frame = Frame::new().fill(palette(ui).raised).corner_radius(8);
            frame.inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                note(ui, t().fingerprint_note);
                let text = RichText::new(fingerprint).monospace().size(11.5);
                ui.label(text);
            });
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
pub fn forget(context: &Context, id: Id, site: &Site, acts: &mut Vec<Act>) -> bool {
    let title = fill(t().forget_title, &[&site.title()]);
    let step = window(context, id, 420.0, &title, |ui| {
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
