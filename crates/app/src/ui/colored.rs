//! Draws texts with the colours of their syntax.

use super::name_list;
use crate::{
    i18n::t,
    syntax::{self, Colors, Kind, Piece},
    theme::Palette,
};
use egui::{ComboBox, Ui, epaint::text::Row};
use std::{ops::Range, sync::Arc};

/// Cuts a part of a line, which begins at `offset`, where its colour changes.
pub fn parts(part: &str, offset: usize, pieces: &[Piece]) -> Vec<(Range<usize>, Option<Kind>)> {
    // The colours can still be those of the line before it was changed.
    let place = |at: usize| part.floor_char_boundary(at.saturating_sub(offset));
    let mut parts = Vec::new();
    let mut from = 0;
    for piece in pieces {
        let (start, end) = (place(piece.range.start).max(from), place(piece.range.end));
        if start < end {
            if from < start {
                parts.push((from..start, None));
            }
            parts.push((start..end, Some(piece.kind)));
            from = end;
        }
    }
    if from < part.len() {
        parts.push((from..part.len(), None));
    }
    parts
}

/// Gives colours to a row that egui has laid out. It is a part of a line that begins at
/// `offset`.
pub fn paint(row: &mut Arc<Row>, pieces: &[Piece], offset: usize, p: &Palette) {
    if !pieces.iter().any(|piece| piece.range.end > offset) {
        return;
    }
    let row = Arc::make_mut(row);
    let (mut at, mut pieces) = (offset, pieces.iter().peekable());
    for index in 0..row.glyphs.len() {
        while pieces.next_if(|piece| piece.range.end <= at).is_some() {}
        let glyph = &row.glyphs[index];
        if let Some(piece) = pieces.peek().filter(|piece| piece.range.contains(&at)) {
            let next = row.glyphs.get(index + 1);
            let next = next.map(|next| next.first_vertex as usize);
            let end = next.unwrap_or(row.visuals.glyph_vertex_range.end);
            let color = piece.kind.color(p);
            for vertex in &mut row.visuals.mesh.vertices[glyph.first_vertex as usize..end] {
                vertex.color = color;
            }
        }
        at += glyph.chr.len_utf8();
    }
}

/// Lets the user choose another syntax than the one that was found.
pub fn syntaxes(ui: &mut Ui, id: &str, colors: &Colors) {
    let old = colors.syntax();
    let mut chosen = old;
    let shown = ComboBox::from_id_salt(id)
        .selected_text(old.unwrap_or(t().no_syntax))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, None, t().no_syntax);
            for name in syntax::names() {
                ui.selectable_value(&mut chosen, Some(name), name);
            }
        });
    name_list(&shown.response, t().syntax, old.unwrap_or(t().no_syntax));
    shown.response.on_hover_text(t().syntax);
    if chosen != old {
        colors.set_syntax(chosen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_cut_where_the_colour_changes() {
        let piece = |range, kind| Piece { range, kind };
        let pieces = [
            piece(0..2, Kind::Keyword),
            piece(3..6, Kind::Function),
            piece(6..9, Kind::Text),
        ];
        let show = |part: &str, offset| {
            let parts = parts(part, offset, &pieces);
            let show = parts
                .iter()
                .map(|(range, kind)| (&part[range.clone()], *kind));
            show.map(|(text, kind)| (text.to_owned(), kind))
                .collect::<Vec<_>>()
        };
        let part = |text: &str, kind| (text.to_owned(), kind);
        let all = [
            part("fn", Some(Kind::Keyword)),
            part(" ", None),
            part("abc", Some(Kind::Function)),
            part("\"x\"", Some(Kind::Text)),
            part(";", None),
        ];
        assert_eq!(show("fn abc\"x\";", 0), all);
        // Another part of the line begins later.
        let rest = [part("c", Some(Kind::Function)), all[3].clone()];
        assert_eq!(show("c\"x\"", 5), rest);
        // The colours of what was there before.
        assert_eq!(show("f", 0), [part("f", Some(Kind::Keyword))]);
        let old = [
            part("é", Some(Kind::Keyword)),
            part("é", Some(Kind::Function)),
        ];
        assert_eq!(show("éé", 0), old);
        assert!(show("", 0).is_empty());
    }
}
