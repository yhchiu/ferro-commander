//! Asks before files are fetched that are only in the cloud.

use super::primary_button;
use crate::{
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{Align, CornerRadius, Frame, Label, Layout, Margin, RichText, Stroke, Ui};
use egui_phosphor::regular as icon;
use ferro_core::online::Missing;

pub fn question(missing: Missing) -> String {
    let mut parts = Vec::new();
    if missing.files > 0 {
        let size = format::size(missing.bytes);
        parts.push(fill(t().online_only_question, &[&missing.files, &size]));
    }
    if missing.archives > 0 {
        let size = format::size(missing.archive_bytes);
        parts.push(fill(t().archives_question, &[&missing.archives, &size]));
    }
    parts.join(" ")
}

/// The question above the results of a search, which go on being shown. Returns whether to
/// fetch the files, once there is an answer.
pub fn banner(ui: &mut Ui, missing: Missing) -> Option<bool> {
    let p = palette(ui);
    let frame = Frame::new()
        .fill(p.accent.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0_f32, p.accent.gamma_multiply(0.5)))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(12, 8));
    let show = |ui: &mut Ui| {
        let mut answer = None;
        let accept = match missing.archives {
            0 => t().download_files,
            _ => t().resume,
        };
        if primary_button(ui, accept, false).clicked() {
            answer = Some(true);
        }
        if ui.button(t().leave_files_out).clicked() {
            answer = Some(false);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let sign = RichText::new(icon::CLOUD_ARROW_DOWN).size(18.0);
            ui.label(sign.color(p.accent_text));
            ui.add(Label::new(question(missing)).wrap());
        });
        answer
    };
    let row = |ui: &mut Ui| {
        let layout = Layout::right_to_left(Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), layout, show)
            .inner
    };
    frame.show(ui, row).inner
}
