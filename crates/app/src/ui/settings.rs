//! The window with the settings. They take effect right away.

use super::{
    dialogs::{buttons, field, window},
    dropdown, note,
};
use crate::{
    app::Act,
    format,
    i18n::{Language, t},
    network::Network,
    settings::{Settings, Theme},
    theme::{self, palette},
};
use egui::{Context, DragValue, Id, RichText, ScrollArea, Ui};
use egui_phosphor::regular as icon;

/// What is needed to draw the dialog.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub settings: &'a Settings,
    pub network: &'a Network,
}

/// Returns whether the dialog stays.
pub fn show(context: &Context, id: Id, sources: Sources, acts: &mut Vec<Act>) -> bool {
    let mut settings = sources.settings.clone();
    let choice = window(context, id, 560.0, t().cmd_settings, |ui| {
        let height = ui.ctx().content_rect().height() - 190.0;
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            appearance(ui, id, &mut settings);
            files(ui, id, &mut settings);
            plugins(ui, sources.network);
        });
        let close = buttons(ui, |ui| ui.button(t().close).clicked());
        close.then_some(super::dialogs::Choice::Leave)
    });
    if settings != *sources.settings {
        acts.push(Act::Set(Box::new(settings)));
    }
    choice.is_none()
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    let color = palette(ui).accent_text;
    ui.label(RichText::new(text).font(theme::semibold(13.0)).color(color));
}

fn appearance(ui: &mut Ui, id: Id, settings: &mut Settings) {
    title(ui, t().appearance);
    ui.columns(3, |columns| {
        let languages = [
            (Language::Auto, t().like_system),
            (Language::English, "English"),
            (Language::TraditionalChinese, "繁體中文"),
        ];
        dropdown(
            &mut columns[0],
            id.with("language"),
            t().language,
            &mut settings.language,
            languages,
        );
        let themes = [
            (Theme::System, t().like_system),
            (Theme::Light, t().light),
            (Theme::Dark, t().dark),
        ];
        dropdown(
            &mut columns[1],
            id.with("theme"),
            t().theme,
            &mut settings.theme,
            themes,
        );
        let mut percent = (settings.zoom * 100.0).round() as u32;
        let before = percent;
        let names = ["75 %", "90 %", "100 %", "110 %", "125 %", "150 %", "200 %"];
        let options = [75, 90, 100, 110, 125, 150, 200].into_iter().zip(names);
        dropdown(
            &mut columns[2],
            id.with("zoom"),
            t().zoom,
            &mut percent,
            options,
        );
        if percent != before {
            settings.zoom = percent as f32 / 100.0;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut settings.compact, t().compact);
        ui.checkbox(&mut settings.sidebar, t().cmd_sidebar);
        ui.checkbox(&mut settings.function_keys, t().show_function_keys);
    });
}

fn files(ui: &mut Ui, id: Id, settings: &mut Settings) {
    title(ui, t().menu_files);
    ui.checkbox(&mut settings.show_hidden, t().cmd_hidden);
    ui.horizontal(|ui| {
        let ask = ui.checkbox(&mut settings.ask_for_large_files, t().ask_for_large_files);
        let limit = DragValue::new(&mut settings.large_file)
            .range(0..=100_000_000)
            .suffix(" MB");
        ui.add_enabled(settings.ask_for_large_files, limit)
            .labelled_by(ask.id);
    });
    ui.columns(2, |columns| {
        let numbers = [(1, "1"), (2, "2"), (3, "3"), (4, "4"), (8, "8")];
        dropdown(
            &mut columns[0],
            id.with("jobs"),
            t().parallel_jobs,
            &mut settings.parallel_jobs,
            numbers,
        );
        field(
            &mut columns[1],
            id.with("terminal"),
            t().terminal_program,
            &mut settings.terminal,
            false,
            None,
        );
    });
    note(ui, t().terminal_note);
}

fn plugins(ui: &mut Ui, network: &Network) {
    title(ui, t().plugins);
    ui.spacing_mut().item_spacing.y = 2.0;
    for plugin in &network.plugins {
        let manifest = &plugin.manifest;
        ui.horizontal(|ui| {
            let color = palette(ui).success;
            ui.label(RichText::new(icon::CHECK_CIRCLE).size(16.0).color(color));
            ui.label(manifest.name.get(t().code));
            note(
                ui,
                format!("{} · {}", manifest.version, manifest.schemes.join(", ")),
            );
        })
        .response
        .on_hover_text(plugin.path.display().to_string());
    }
    for (path, error) in &network.failed {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        super::complaint(ui, &format!("{name}: {}", format::error(error)));
    }
    if network.plugins.is_empty() && network.failed.is_empty() {
        note(ui, t().no_plugins);
    }
    if let Some(folder) = &network.plugin_folder {
        note(ui, format!("{} {}", t().plugin_folder, folder.display()));
    }
}
