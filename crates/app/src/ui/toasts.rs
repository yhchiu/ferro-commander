//! Short messages that go away on their own.

use super::{icon_button, settings_link};
use crate::{app::Act, format, i18n::t, theme::palette};
use egui::{Align2, Area, Context, Frame, Id, Margin, Order, RichText, Stroke, vec2};
use egui_phosphor::regular as icon;
use ferro_vfs::{Shortage, VfsError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
}

struct Toast {
    tone: Tone,
    title: String,
    text: String,
    /// Whether the settings for temporary files can help.
    shortage: Option<Shortage>,
    until: Instant,
}

#[derive(Default)]
pub struct Toasts(Vec<Toast>);

impl Toasts {
    pub fn good(&mut self, title: String) {
        self.add(Tone::Good, title, String::new(), None);
    }

    pub fn bad(&mut self, title: String, text: String) {
        self.add(Tone::Bad, title, text, None);
    }

    /// Says why something failed.
    pub fn failed(&mut self, title: String, error: &VfsError) {
        let shortage = error.shortage.as_deref().cloned();
        self.add(Tone::Bad, title, format::error(error), shortage);
    }

    fn add(&mut self, tone: Tone, title: String, text: String, shortage: Option<Shortage>) {
        // Trying again and again does not fill the screen.
        self.0
            .retain(|toast| (&toast.title, &toast.text) != (&title, &text));
        let seconds = if tone == Tone::Good { 4 } else { 10 };
        self.0.push(Toast {
            tone,
            title,
            text,
            shortage,
            until: Instant::now() + Duration::from_secs(seconds),
        });
    }

    /// `below` is the height of what they must not cover.
    pub fn show(&mut self, context: &Context, below: f32, acts: &mut Vec<Act>) {
        let now = Instant::now();
        self.0.retain(|toast| toast.until > now);
        let Some(next) = self.0.iter().map(|toast| toast.until).min() else {
            return;
        };
        context.request_repaint_after(next - now);
        let mut closed = None;
        Area::new(Id::new("toasts"))
            .order(Order::Tooltip)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -52.0 - below))
            .show(context, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for (index, toast) in self.0.iter().enumerate() {
                    let p = palette(ui);
                    let (symbol, color) = match toast.tone {
                        Tone::Good => (icon::CHECK_CIRCLE, p.success),
                        Tone::Bad => (icon::WARNING_CIRCLE, p.danger),
                    };
                    let frame = Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .shadow(ui.visuals().popup_shadow)
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(14, 10));
                    frame.show(ui, |ui| {
                        ui.set_width(320.0);
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(symbol).size(18.0).color(color));
                            ui.vertical(|ui| {
                                ui.set_width(256.0);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.label(RichText::new(&toast.title).strong());
                                if !toast.text.is_empty() {
                                    super::note(ui, &toast.text);
                                }
                                if settings_link(ui, toast.shortage.as_ref(), acts) {
                                    closed = Some(index);
                                }
                            });
                            if icon_button(ui, icon::X, t().close, 20.0).clicked() {
                                closed = Some(index);
                            }
                        });
                    });
                }
            });
        if let Some(index) = closed {
            self.0.remove(index);
        }
    }
}
