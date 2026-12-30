//! What shows at a glance what something is: a letter of the font for icons, or a picture that
//! the system has for it.

use crate::{icons, theme::palette};
use egui::{
    Align2, Atom, Button, Color32, FontId, Id, Rect, Response, RichText, TextureHandle, Ui, Vec2,
    pos2, vec2,
};

#[derive(Debug, Clone, Copy)]
pub struct Symbol<'a> {
    pub glyph: &'a str,
    /// The command line of a program. If it has an icon, that is shown instead.
    pub program: Option<&'a str>,
}

impl<'a> From<&'a str> for Symbol<'a> {
    fn from(glyph: &'a str) -> Self {
        Self {
            glyph,
            program: None,
        }
    }
}

impl Symbol<'_> {
    /// `size` is that of the font.
    fn picture(&self, ui: &Ui, size: f32) -> Option<Picture> {
        let line = self.program?;
        Picture::get(ui, size, |style| icons::of_program(ui.ctx(), line, style))
    }

    /// Draws it in the middle. Pictures have colors of their own.
    pub fn paint(&self, ui: &Ui, area: Rect, size: f32, color: Color32) {
        if let Some(picture) = self.picture(ui, size) {
            return picture.paint(ui, area, 1.0);
        }
        let (middle, font) = (Align2::CENTER_CENTER, FontId::proportional(size));
        ui.painter()
            .text(area.center(), middle, self.glyph, font, color);
    }

    /// Adds a button that has this symbol somewhere between its texts.
    pub fn button<'b>(
        &self,
        ui: &mut Ui,
        size: f32,
        button: impl FnOnce(Atom<'b>) -> Button<'b>,
    ) -> Response {
        let Some(picture) = self.picture(ui, size) else {
            return ui.add(button(RichText::new(self.glyph).size(size).into()));
        };
        let place = Id::new("symbol");
        let shown = button(Atom::custom(place, Vec2::splat(size))).atom_ui(ui);
        if let Some(area) = shown.rect(place) {
            picture.paint(ui, area, 1.0);
        }
        shown.response
    }
}

/// An icon of the system.
pub struct Picture {
    texture: TextureHandle,
    /// Of the longer side.
    pixels: f32,
}

impl Picture {
    /// One that looks as large as letters of this size.
    pub fn get(
        ui: &Ui,
        size: f32,
        get: impl FnOnce(icons::Style) -> Option<TextureHandle>,
    ) -> Option<Self> {
        // Letters leave some space around them, pictures do not.
        let pixels = (size / 17.0 * 16.0 * ui.pixels_per_point()).round();
        let style = icons::Style {
            pixels: pixels as u32,
            text: palette(ui).text,
        };
        let texture = get(style)?;
        Some(Self { texture, pixels })
    }

    /// Draws it in the middle, sharp if it has the right size.
    pub fn paint(&self, ui: &Ui, area: Rect, faded: f32) {
        let natural = self.texture.size_vec2();
        let size = natural * (self.pixels / natural.max_elem()).min(1.0);
        let scale = ui.pixels_per_point();
        let start = area.center().to_vec2() * scale - size / 2.0;
        let start = vec2(start.x.round(), start.y.round()) / scale;
        let place = Rect::from_min_size(start.to_pos2(), size / scale);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let color = Color32::WHITE.gamma_multiply(faded);
        ui.painter().image(self.texture.id(), place, whole, color);
    }
}
