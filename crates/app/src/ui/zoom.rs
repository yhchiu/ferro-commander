//! How large everything is, and texts on their own. This goes in steps, so that every size can
//! be tested, and so that characters are only drawn for a few sizes.

use super::{name_list, scroll::Scroll, text_width};
use crate::i18n::t;
use egui::{
    ComboBox, Context, Event, FontId, Id, InputState, MouseWheelUnit, Rect, Ui,
    gui_zoom::kb_shortcuts,
};

/// For the whole window, in percent.
pub const INTERFACE: &[u32] = &[75, 90, 100, 110, 125, 150, 175, 200];

/// For texts in the viewer, the editor and the comparison, in percent.
pub const TEXTS: &[u32] = &[75, 90, 100, 110, 125, 150, 175, 200, 250, 300];

/// What the user wants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zoom {
    /// So many steps, larger if it is more than 0.
    By(i32),
    To(f32),
}

impl Zoom {
    /// What becomes of a zoom that was `old`.
    pub fn apply(self, steps: &[u32], old: f32) -> f32 {
        let old = percent(old);
        let count = |by: i32| by.unsigned_abs() as usize - 1;
        let new = match self {
            Self::To(zoom) => nearest(steps, zoom),
            Self::By(0) => old,
            Self::By(by @ 1..) => {
                let mut larger = steps.iter().filter(|step| **step > old);
                let last = steps.last().copied();
                larger.nth(count(by)).copied().or(last).unwrap_or(old)
            }
            Self::By(by) => {
                let mut smaller = steps.iter().rev().filter(|step| **step < old);
                let first = steps.first().copied();
                smaller.nth(count(by)).copied().or(first).unwrap_or(old)
            }
        };
        new as f32 / 100.0
    }
}

pub fn percent(zoom: f32) -> u32 {
    (zoom * 100.0).round() as u32
}

/// The step that is next to a zoom, which can come from a file that somebody changed.
fn nearest(steps: &[u32], zoom: f32) -> u32 {
    let wanted = percent(zoom);
    let nearest = steps.iter().min_by_key(|step| step.abs_diff(wanted));
    nearest.copied().unwrap_or(100)
}

/// Takes the keys for this, so that nobody else reacts to them.
pub fn keys(ui: &Ui) -> Option<Zoom> {
    use kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
    let count = |input: &mut InputState, shortcut: &egui::KeyboardShortcut| {
        input.count_and_consume_key(shortcut.modifiers, shortcut.logical_key) as i32
    };
    ui.input_mut(|input| {
        if input.consume_shortcut(&ZOOM_RESET) {
            return Some(Zoom::To(1.0));
        }
        let larger = count(input, &ZOOM_IN) + count(input, &ZOOM_IN_SECONDARY);
        let steps = larger - count(input, &ZOOM_OUT);
        (steps != 0).then_some(Zoom::By(steps))
    })
}

/// How many steps the wheel was turned over an area while Ctrl is down, up being more
/// than 0. One notch is one step. Two fingers that move apart do the same.
pub fn turned(ui: &Ui, area: Rect) -> i32 {
    /// What touchpads send instead of a notch.
    const NOTCH: f32 = 50.0;
    /// For the logarithm of how far fingers moved apart.
    const FINGERS: f32 = 5.0;
    let id = Id::new("zoom-wheel");
    if !ui.rect_contains_pointer(area) {
        return 0;
    }
    let turned = ui.input(|input| {
        let events = input.events.iter().map(|event| match event {
            Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } if modifiers.command => match unit {
                MouseWheelUnit::Point => delta.y / NOTCH,
                MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
            },
            Event::Zoom(factor) => factor.ln() * FINGERS,
            _ => 0.0,
        });
        let touch = input.multi_touch().map(|touch| touch.zoom_delta);
        events.sum::<f32>() + touch.map_or(0.0, |factor| factor.ln() * FINGERS)
    });
    if turned == 0.0 {
        return 0;
    }
    // What is left after turning back would delay the first step.
    let rest = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0);
    let rest = if rest * turned < 0.0 { 0.0 } else { rest };
    let steps = (rest + turned).trunc();
    ui.data_mut(|data| data.insert_temp(id, rest + turned - steps));
    steps as i32
}

/// The same as [`turned`] as a wish.
pub fn wheel(ui: &Ui, area: Rect) -> Option<Zoom> {
    match turned(ui, area) {
        0 => None,
        steps => Some(Zoom::By(steps)),
    }
}

/// Lets the user choose how large texts are.
pub fn choose(ui: &mut Ui) -> Option<Zoom> {
    let old = percent(texts(ui.ctx()));
    let mut new = old;
    let shown = ComboBox::from_id_salt("text-zoom")
        .width(72.0)
        // All of them are visible at once.
        .height(400.0)
        .selected_text(format!("{old} %"))
        .show_ui(ui, |ui| {
            for step in TEXTS {
                ui.selectable_value(&mut new, *step, format!("{step} %"));
            }
        });
    name_list(&shown.response, t().text_zoom, &format!("{old} %"));
    shown.response.on_hover_text(t().text_zoom);
    (new != old).then(|| Zoom::To(new as f32 / 100.0))
}

fn id() -> Id {
    Id::new("text-zoom")
}

/// Sets how large texts are from now on.
pub fn set_texts(context: &Context, zoom: f32) {
    context.data_mut(|data| data.insert_temp(id(), zoom));
}

/// How large texts are.
pub fn texts(context: &Context) -> f32 {
    context.data(|data| data.get_temp(id())).unwrap_or(1.0)
}

/// How texts with a fixed width look in the viewer, the editor and the comparison.
#[derive(Clone)]
pub struct Look {
    pub zoom: f32,
    pub font: FontId,
    /// The height of a row.
    pub row: f32,
    /// How much of it the text needs, which is at its top.
    pub text: f32,
    /// The width of a character.
    pub advance: f32,
}

impl Look {
    pub fn of(ui: &Ui) -> Self {
        let zoom = texts(ui.ctx());
        let font = FontId::monospace(13.0 * zoom);
        // Some fonts have high lines.
        let text = ui.fonts_mut(|fonts| fonts.row_height(&font));
        let pixels = ui.pixels_per_point();
        Self {
            zoom,
            row: (18.0 * zoom * pixels).round().max((text * pixels).ceil()) / pixels,
            text,
            advance: text_width(ui, "0", font.clone()),
            font,
        }
    }

    /// Finds out how many bytes fit into a row, if so many of them need `columns`
    /// characters, and keeps the first one at the top.
    pub fn fit_bytes(
        &self,
        room: f32,
        columns: impl Fn(u64) -> usize,
        width: &mut u64,
        rows: &mut Scroll,
    ) {
        let fits = |width: &u64| columns(*width) as f32 * self.advance <= room;
        let new = [16, 8, 4].into_iter().find(fits).unwrap_or(2);
        if new != *width {
            rows.top = rows.top * *width / new;
            *width = new;
        }
    }

    /// For the numbers of the lines.
    pub fn small(&self) -> FontId {
        FontId::monospace(11.5 * self.zoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;
    use egui::{FontData, FontDefinitions, FontTweak};

    #[test]
    fn a_zoom_goes_from_step_to_step() {
        let by = |steps, old| Zoom::By(steps).apply(TEXTS, old);
        assert_eq!(by(1, 1.0), 1.1);
        assert_eq!(by(-1, 1.0), 0.9);
        assert_eq!(by(3, 1.0), 1.5);
        assert_eq!(by(-2, 1.5), 1.1);
        assert_eq!(by(0, 1.5), 1.5);
        // At the ends.
        assert_eq!(by(1, 3.0), 3.0);
        assert_eq!(by(20, 1.0), 3.0);
        assert_eq!(by(-1, 0.75), 0.75);
        assert_eq!(by(i32::MIN, 1.0), 0.75);
        // Every step can be reached and left.
        for pair in TEXTS.windows(2) {
            let (small, large) = (pair[0] as f32 / 100.0, pair[1] as f32 / 100.0);
            assert_eq!(by(1, small), large);
            assert_eq!(by(-1, large), small);
        }
        // From between two steps, and from outside.
        assert_eq!(by(1, 1.05), 1.1);
        assert_eq!(by(-1, 1.05), 1.0);
        assert_eq!(by(1, 9.0), 3.0);
        assert_eq!(by(-1, 0.1), 0.75);
    }

    #[test]
    fn a_zoom_from_a_file_becomes_one_of_the_steps() {
        let to = |zoom| Zoom::To(zoom).apply(TEXTS, 1.0);
        for step in TEXTS {
            assert_eq!(percent(to(*step as f32 / 100.0)), *step);
        }
        assert_eq!(to(1.04), 1.0);
        assert_eq!(to(1.3), 1.25);
        assert_eq!(to(0.0), 0.75);
        assert_eq!(to(-3.0), 0.75);
        assert_eq!(to(99.0), 3.0);
        assert_eq!(to(f32::INFINITY), 3.0);
        assert_eq!(to(f32::NAN), 0.75);
    }

    /// What a text with a fixed width looks like at a zoom.
    fn look(chosen: theme::Chosen, zoom: f32) -> Look {
        let context = Context::default();
        context.set_fonts(theme::fonts(chosen, Vec::new()));
        set_texts(&context, zoom);
        let mut look = None;
        _ = context.run_ui(Default::default(), |ui| look = Some(Look::of(ui)));
        look.unwrap()
    }

    #[test]
    fn rows_are_high_enough_for_every_font() {
        for step in TEXTS {
            let zoom = *step as f32 / 100.0;
            let usual = look(theme::Chosen::default(), zoom);
            assert_eq!(usual.row, (18.0 * zoom).round(), "{step} %");
            assert!(usual.text <= usual.row);
            assert!(
                (usual.advance - 7.83 * zoom).abs() < 0.6,
                "{}",
                usual.advance
            );
            // One with lines of about 1.9 times its size.
            let tweak = FontTweak {
                scale: 1.6,
                ..Default::default()
            };
            let hack = FontData::clone(&FontDefinitions::default().font_data["Hack"]);
            let chosen = theme::Chosen {
                fixed: Some(hack.tweak(tweak)),
                ..Default::default()
            };
            let high = look(chosen, zoom);
            assert!(high.row > 23.0 * zoom, "{step} %");
            assert!(high.text <= high.row, "{step} %");
        }
    }
}
