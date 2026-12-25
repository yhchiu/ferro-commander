//! Divides the rows of a list into columns.
//!
//! The name takes what the others leave. All others are told by a list of
//! [`Field`]s, so that showing something else only takes another list.

use egui::{Align, Rangef};
use ferro_core::sort::Column;
use std::collections::HashMap;

/// Between two columns.
pub const GAP: f32 = 14.0;
/// What the name keeps, icon included, when the user makes another column wider.
const NAME: f32 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    Points(f32),
    /// Of what the columns with fixed widths leave to the name and this one.
    Share(f32),
}

/// A column next to the name.
#[derive(Debug, PartialEq)]
pub struct Field {
    pub column: Column,
    pub align: Align,
    pub usual: Width,
    pub smallest: f32,
    /// Shown only if the name still gets more than this. Columns that ask for less are more
    /// important.
    pub leaves: f32,
}

/// For [`Field::leaves`]: shown even if there is no room for the name.
pub const ALWAYS: f32 = f32::NEG_INFINITY;

impl Field {
    fn is_share(&self) -> bool {
        matches!(self.usual, Width::Share(_))
    }

    /// The width that is needed to show it at all. Narrow panes first take away what the user
    /// added to the usual width.
    fn least(&self, widths: &Widths) -> f32 {
        let usual = match self.usual {
            Width::Points(width) => width,
            Width::Share(_) => self.smallest,
        };
        widths.get(self.column).map_or(usual, |own| own.min(usual))
    }
}

/// What the user chose instead of the usual widths.
#[derive(Debug, Default)]
pub struct Widths(HashMap<Column, f32>);

impl Widths {
    fn get(&self, column: Column) -> Option<f32> {
        self.0.get(&column).copied()
    }

    /// Moves the line in front of a column to `x`.
    pub fn drag(&mut self, place: &Place, x: f32) {
        let width = place.range.max - x - GAP / 2.0;
        let (smallest, widest) = (place.field.smallest, place.widest);
        let width = width.clamp(smallest, widest.max(smallest));
        self.0.insert(place.field.column, width);
    }

    /// Goes back to the usual width.
    pub fn reset(&mut self, column: Column) {
        self.0.remove(&column);
    }
}

/// Where a column is.
#[derive(Debug)]
pub struct Place {
    pub field: &'static Field,
    pub range: Rangef,
    /// How wide it can become without pushing out something else.
    widest: f32,
}

#[derive(Debug)]
pub struct Columns {
    pub name: Rangef,
    /// From the left to the right.
    pub others: Vec<Place>,
}

/// Divides `row`. The fields come in the order in which they are shown.
pub fn divide(
    row: Rangef,
    fields: impl Iterator<Item = &'static Field>,
    widths: &Widths,
) -> Columns {
    let fields: Vec<_> = fields.collect();
    let mut order: Vec<_> = (0..fields.len()).collect();
    order.sort_by(|a, b| {
        let key = |index: &usize| (fields[*index].is_share(), fields[*index].leaves);
        let ((a_share, a), (b_share, b)) = (key(a), key(b));
        a_share.cmp(&b_share).then(a.total_cmp(&b))
    });

    // Which ones are there?
    let mut room = row.span();
    let mut shown: Vec<usize> = Vec::new();
    let mut is_full = [false; 2];
    for index in order {
        let field = fields[index];
        let is_full = &mut is_full[usize::from(field.is_share())];
        let rest = room - field.least(widths) - GAP;
        *is_full |= rest <= field.leaves;
        if !*is_full {
            room = rest;
            shown.push(index);
        }
    }

    // How wide are they?
    let mut spare = (room - NAME).max(0.0);
    let mut rest = row.span();
    let mut found = Vec::new();
    for index in shown {
        let field = fields[index];
        let least = field.least(widths);
        let more = match widths.get(field.column) {
            Some(own) => (own - least).clamp(0.0, spare),
            None => 0.0,
        };
        spare -= more;
        // What nobody else can have.
        let taken = least + more;
        let width = match (field.usual, widths.get(field.column)) {
            (Width::Share(share), None) => rest * share,
            _ => taken,
        };
        if !field.is_share() {
            rest -= width + GAP;
        }
        found.push((index, taken, width));
    }

    // Where are they?
    found.sort_by_key(|(index, ..)| *index);
    let mut right = row.max;
    let mut others = Vec::with_capacity(found.len());
    for (index, taken, width) in found.into_iter().rev() {
        others.push(Place {
            field: fields[index],
            range: Rangef::new(right - width, right),
            widest: (taken + spare).max(width),
        });
        right -= width + GAP;
    }
    others.reverse();
    Columns {
        name: Rangef::new(row.min, right),
        others,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: Field = Field {
        column: Column::Folder,
        align: Align::Min,
        usual: Width::Share(0.5),
        smallest: 60.0,
        leaves: 50.0,
    };
    const EXTENSION: Field = Field {
        column: Column::Extension,
        align: Align::Min,
        usual: Width::Points(50.0),
        smallest: 30.0,
        leaves: 200.0,
    };
    const SIZE: Field = Field {
        column: Column::Size,
        align: Align::Max,
        usual: Width::Points(70.0),
        smallest: 40.0,
        leaves: ALWAYS,
    };
    const MODIFIED: Field = Field {
        column: Column::Modified,
        align: Align::Max,
        usual: Width::Points(110.0),
        smallest: 40.0,
        leaves: 150.0,
    };
    static PLAIN: [Field; 3] = [EXTENSION, SIZE, MODIFIED];
    static MIXED: [Field; 3] = [FOLDER, SIZE, MODIFIED];

    fn widths(widths: &[(Column, f32)]) -> Widths {
        Widths(widths.iter().copied().collect())
    }

    /// The width of the name and all other columns, from the left to the right.
    fn divided(width: f32, fields: &'static [Field], widths: &Widths) -> String {
        let row = Rangef::new(10.0, 10.0 + width);
        let columns = divide(row, fields.iter(), widths);
        let mut text = format!("{}", columns.name.span());
        let mut end = columns.name.max;
        assert_eq!(columns.name.min, row.min);
        for place in &columns.others {
            assert!((place.range.min - end - GAP).abs() < 0.01, "{columns:?}");
            assert!(place.widest >= place.range.span(), "{columns:?}");
            end = place.range.max;
            text += &format!(" {:?} {}", place.field.column, place.range.span());
        }
        assert_eq!(end, row.max, "{columns:?}");
        text
    }

    #[test]
    fn narrow_panes_leave_columns_out() {
        let usual = Widths::default();
        let expect = |width: f32, text: &str| {
            assert_eq!(divided(width, &PLAIN, &usual), text);
        };
        expect(500.0, "228 Extension 50 Size 70 Modified 110");
        expect(473.0, "201 Extension 50 Size 70 Modified 110");
        expect(472.0, "264 Size 70 Modified 110");
        expect(359.0, "151 Size 70 Modified 110");
        expect(358.0, "274 Size 70");
        expect(90.0, "6 Size 70");
        let expect = |width: f32, text: &str| {
            assert_eq!(divided(width, &MIXED, &usual), text);
        };
        expect(500.0, "132 Folder 146 Size 70 Modified 110");
        // The share is not important for the others, but needs room of its own.
        expect(332.0, "110 Folder 124 Size 70");
        expect(200.0, "116 Size 70");
    }

    #[test]
    fn chosen_widths_take_from_the_name() {
        let wide = widths(&[(Column::Modified, 160.0)]);
        assert_eq!(
            divided(500.0, &PLAIN, &wide),
            "178 Extension 50 Size 70 Modified 160"
        );
        // The name keeps enough, and nothing else is pushed out.
        let widest = widths(&[(Column::Modified, 900.0)]);
        assert_eq!(
            divided(500.0, &PLAIN, &widest),
            "100 Extension 50 Size 70 Modified 238"
        );
        // What is narrower stays longer.
        let narrow = widths(&[(Column::Modified, 60.0)]);
        assert_eq!(divided(309.0, &PLAIN, &narrow), "151 Size 70 Modified 60");
        assert_eq!(divided(308.0, &PLAIN, &narrow), "224 Size 70");
        // Only the folder has a share, which gives way.
        assert_eq!(
            divided(500.0, &MIXED, &wide),
            "107 Folder 121 Size 70 Modified 160"
        );
        let both = widths(&[(Column::Folder, 900.0), (Column::Size, 90.0)]);
        assert_eq!(
            divided(500.0, &MIXED, &both),
            "100 Folder 158 Size 90 Modified 110"
        );
    }

    #[test]
    fn lines_are_dragged_as_far_as_possible() {
        let row = Rangef::new(0.0, 500.0);
        let mut widths = Widths::default();
        let mut drag = |fields: &'static [Field], column: Column, by: f32| {
            let columns = divide(row, fields.iter(), &widths);
            let mut places = columns.others.iter();
            let place = places.find(|place| place.field.column == column).unwrap();
            widths.drag(place, place.range.min - GAP / 2.0 - by);
            divided(500.0, fields, &widths)
        };
        let result = drag(&PLAIN, Column::Size, 20.0);
        assert_eq!(result, "208 Extension 50 Size 90 Modified 110");
        let result = drag(&PLAIN, Column::Extension, -90.0);
        assert_eq!(result, "228 Extension 30 Size 90 Modified 110");
        let result = drag(&PLAIN, Column::Modified, 900.0);
        assert_eq!(result, "100 Extension 30 Size 90 Modified 238");
        let result = drag(&PLAIN, Column::Extension, 10.0);
        assert_eq!(result, "100 Extension 30 Size 90 Modified 238");
        let result = drag(&PLAIN, Column::Modified, -128.0);
        assert_eq!(result, "228 Extension 30 Size 90 Modified 110");

        let result = drag(&MIXED, Column::Folder, 10.0);
        assert_eq!(result, "112 Folder 146 Size 90 Modified 110");
        let result = drag(&MIXED, Column::Folder, 90.0);
        assert_eq!(result, "100 Folder 158 Size 90 Modified 110");
        let result = drag(&MIXED, Column::Folder, -120.0);
        assert_eq!(result, "198 Folder 60 Size 90 Modified 110");
        for column in [Column::Size, Column::Folder, Column::Modified] {
            widths.reset(column);
        }
        let result = divided(500.0, &MIXED, &widths);
        assert_eq!(result, divided(500.0, &MIXED, &Widths::default()));
    }
}
