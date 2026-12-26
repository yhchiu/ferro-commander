//! Markdown as a document.

use super::{
    rows::{TAB, byte_at, paint_part, shown_before, word_at},
    select::{Places, Selection},
};
use crate::{
    background::Task,
    markdown::{
        Article, Block, Cell, Gap, Inside, Kind, Mark, Span, Style, Table, Target, is_dense,
    },
    syntax,
    theme::{self, Palette, palette},
    ui::{scroll::places, text_width, zoom::Look},
    words::Words,
};
use egui::{
    Align2, Context, CornerRadius, CursorIcon, FontId, Galley, Popup, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextFormat, Ui, Vec2, WidgetInfo, WidgetType, pos2,
    text::{CCursor, LayoutJob},
    vec2,
};
use egui_phosphor::regular as icon;
use std::{ops::Range, sync::Arc};

/// Longer lines are hard to read.
const WIDEST: f32 = 860.0;
const SIZE: f32 = 14.5;
const QUOTE: f32 = 18.0;
const LIST: f32 = 26.0;
/// Around the text of a cell of a table.
const PADDING: Vec2 = vec2(10.0, 5.0);
/// Around code.
const EDGE: f32 = 10.0;

/// The parts of code with their kinds, in their order.
type Colored = Vec<(Range<usize>, syntax::Kind)>;

/// Where to go as soon as the size of everything is known.
#[derive(Clone, Copy)]
enum Goal {
    Start,
    End,
    /// A byte of the text.
    At(usize),
    /// With something above it, which helps to understand it.
    Around(usize),
}

/// An article on the screen.
pub struct Paper {
    article: Arc<Article>,
    coloring: Option<Task<Colored>>,
    colors: Option<Colored>,
    /// The block at the top, and how much of it is above the screen.
    top: (usize, f32),
    goal: Option<Goal>,
    /// How far to scroll down, in points.
    steps: f32,
    /// Scrolling less than a point.
    rest: f32,
    /// How high blocks are, as far as this is known for a width and a zoom.
    heights: Vec<Option<f32>>,
    width: f32,
    zoom: f32,
    /// How high a row of code is.
    row: f32,
    found: Option<Range<usize>>,
    pub selection: Selection,
}

/// A cell with its lines.
struct Lines {
    /// Where the cell begins, from the left side of the block.
    left: f32,
    /// Where the text begins, from the corner of the block.
    corner: Vec2,
    /// How much of the space between lines is above them.
    lead: f32,
    galley: Arc<Galley>,
}

/// A block with its lines.
struct Laid {
    /// Above it.
    gap: f32,
    /// With the gap.
    height: f32,
    /// Where it begins to the right of quotes and marks.
    left: f32,
    cells: Vec<Lines>,
    /// The widths of the columns of a table.
    columns: Vec<f32>,
}

/// A block on the screen.
struct Placed<'a> {
    block: &'a Block,
    laid: Laid,
    corner: Pos2,
}

struct OnScreen<'a> {
    article: &'a Article,
    blocks: Vec<Placed<'a>>,
}

impl OnScreen<'_> {
    /// The cell next to the pointer, and the byte in it.
    fn at(&self, pointer: Pos2) -> (Range<usize>, usize) {
        let mut blocks = self.blocks.iter().rev();
        let placed = blocks.find(|placed| placed.corner.y <= pointer.y);
        let Some(placed) = placed.or(self.blocks.first()) else {
            return (0..0, 0);
        };
        let place = pointer - placed.corner;
        let mut found = None;
        for (lines, cell) in placed.laid.cells.iter().zip(&placed.block.cells) {
            if found.is_none() || lines.left <= place.x {
                found = Some((lines, cell));
            }
        }
        let Some((lines, cell)) = found else {
            return (placed.block.start..placed.block.start, 0);
        };
        let cursor = lines.galley.cursor_from_pos(place - lines.corner);
        let text = &self.article.text[cell.range.clone()];
        (cell.range.clone(), byte_at(text, cursor.index))
    }

    /// The link that is really under the pointer.
    fn link(&self, pointer: Pos2) -> Option<u32> {
        for placed in &self.blocks {
            for (lines, cell) in placed.laid.cells.iter().zip(&placed.block.cells) {
                let place = pointer - placed.corner - lines.corner;
                let mut before = 0;
                for row in &lines.galley.rows {
                    if row.rect().contains(place.to_pos2()) {
                        let left = place.x - row.pos.x;
                        let mut glyphs = row.glyphs.iter();
                        let glyph = glyphs.position(|glyph| {
                            (glyph.pos.x..glyph.pos.x + glyph.advance_width).contains(&left)
                        })?;
                        let text = &self.article.text[cell.range.clone()];
                        let byte = cell.range.start + byte_at(text, before + glyph);
                        let mut spans = cell.spans.iter();
                        return spans.find(|span| span.range.contains(&byte))?.style.link;
                    }
                    before += row.char_count_including_newline();
                }
            }
        }
        None
    }
}

impl Places for OnScreen<'_> {
    fn place(&self, pointer: Pos2) -> u64 {
        let (cell, at) = self.at(pointer);
        (cell.start + at) as u64
    }

    fn word(&self, pointer: Pos2) -> Range<u64> {
        let (cell, at) = self.at(pointer);
        let word = word_at(&self.article.text[cell.clone()], at);
        (cell.start + word.start) as u64..(cell.start + word.end) as u64
    }
}

/// How much space the columns of a table need so that no line has to be broken.
fn wanted(ui: &Ui, text: &str, table: &Table, zoom: f32) -> Vec<f32> {
    let cells = table.longest.iter().map(|cell| {
        // More does not fit in any case.
        let start: String = text[cell.clone()].chars().take(200).collect();
        // Other cells have fewer characters, but these can be wider.
        let width = text_width(ui, &start, theme::semibold(SIZE * zoom)) * 1.08;
        width.max(16.0 * zoom) + (4.0 + 2.0 * PADDING.x) * zoom
    });
    cells.collect()
}

/// Divides the space among columns. Those with little text get what they want.
fn columns(wanted: &[f32], room: f32) -> Vec<f32> {
    let mut widths = vec![0.0; wanted.len()];
    let mut open: Vec<_> = (0..wanted.len()).collect();
    let mut room = room;
    while !open.is_empty() {
        let share = room / open.len() as f32;
        let (small, large): (Vec<_>, Vec<_>) = open.into_iter().partition(|&i| wanted[i] <= share);
        if small.is_empty() {
            for column in large {
                widths[column] = share.max(50.0);
            }
            break;
        }
        for column in small {
            widths[column] = wanted[column];
            room -= wanted[column];
        }
        open = large;
    }
    widths
}

fn indent(inside: &[Inside], zoom: f32) -> f32 {
    let widths = inside.iter().map(|inside| match inside {
        Inside::Quote => QUOTE,
        Inside::List => LIST,
    });
    widths.sum::<f32>() * zoom
}

/// Whether all of its text is strong.
fn is_heading(block: &Block) -> bool {
    matches!(
        block.kind,
        Kind::Heading(_) | Kind::Row { is_head: true, .. }
    )
}

fn line_height(kind: Kind, zoom: f32) -> f32 {
    (size_of(kind, zoom) * 1.5).round()
}

fn size_of(kind: Kind, zoom: f32) -> f32 {
    let size = match kind {
        Kind::Heading(1) => 25.0,
        Kind::Heading(2) => 20.5,
        Kind::Heading(3) => 17.5,
        Kind::Heading(4) => 15.5,
        _ => SIZE,
    };
    size * zoom
}

impl Paper {
    pub fn new(article: Article) -> Self {
        Self {
            heights: vec![None; article.blocks.len()],
            article: article.into(),
            coloring: None,
            colors: None,
            top: (0, 0.0),
            goal: None,
            steps: 0.0,
            rest: 0.0,
            width: 0.0,
            zoom: 1.0,
            row: 18.0,
            found: None,
            selection: Selection::default(),
        }
    }

    pub fn text(&self) -> &str {
        &self.article.text
    }

    pub fn selected(&self) -> &str {
        let range = self.selection.range();
        &self.article.text[range.start as usize..range.end as usize]
    }

    pub fn is_busy(&self) -> bool {
        self.coloring.is_some() || self.colors.is_none()
    }

    pub fn poll(&mut self, context: &Context) {
        if self.colors.is_none() && self.coloring.is_none() {
            let article = self.article.clone();
            self.coloring = Some(Task::start_with(context, move |wish| {
                Ok(article.colors(&|| wish.is_gone()))
            }));
        }
        if let Some(result) = self.coloring.as_ref().and_then(Task::poll) {
            self.coloring = None;
            self.colors = Some(result.unwrap_or_default());
        }
    }

    pub fn scroll(&mut self, rows: i64) {
        match rows {
            i64::MIN => (self.goal, self.steps) = (Some(Goal::Start), 0.0),
            i64::MAX => (self.goal, self.steps) = (Some(Goal::End), 0.0),
            rows => self.steps += rows as f32 * self.row,
        }
    }

    /// Goes to the next place with these words. Returns whether there is one.
    pub fn find(&mut self, words: &Words, backwards: bool) -> bool {
        let from = match &self.found {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => self.article.blocks.get(self.top.0).map_or(0, |b| b.start),
        };
        self.found = words.find(&self.article.text, from, backwards);
        if let Some(found) = &self.found {
            self.goal = Some(Goal::Around(found.start));
        }
        self.found.is_some()
    }

    /// The colors of a part of the code.
    fn pieces(&self, part: &Range<usize>) -> &[(Range<usize>, syntax::Kind)] {
        let colors = self.colors.as_deref().unwrap_or_default();
        let from = colors.partition_point(|(range, _)| range.end <= part.start);
        let to = colors.partition_point(|(range, _)| range.start < part.end);
        &colors[from..to.max(from)]
    }

    fn format(&self, block: &Block, style: Style, p: &Palette) -> TextFormat {
        let size = size_of(block.kind, self.zoom);
        let font = if style.is_code || block.kind == Kind::Code {
            FontId::monospace(size - 1.5 * self.zoom)
        } else if style.is_strong || is_heading(block) {
            theme::semibold(size)
        } else {
            FontId::proportional(size)
        };
        let is_quiet = style.is_picture
            || block.kind == Kind::Heading(6)
            || (block.inside.contains(&Inside::Quote) && block.kind != Kind::Code);
        let color = match style.link {
            Some(link) if self.article.target(link) != Target::Nothing => p.accent_text,
            _ if is_quiet => p.dim,
            _ => p.text,
        };
        let line_height = match style.is_code {
            _ if block.kind == Kind::Code => self.row,
            // It is moved down for this, until it stands on the same line.
            true => line_height(block.kind, self.zoom) - 2.0 * self.zoom,
            false => line_height(block.kind, self.zoom),
        };
        TextFormat {
            italics: style.is_emphasized || style.is_picture,
            strikethrough: match style.is_struck {
                true => Stroke::new(1.0_f32, color),
                false => Stroke::NONE,
            },
            line_height: Some(line_height),
            ..TextFormat::simple(font, color)
        }
    }

    /// Breaks the lines of a block.
    fn lay(&self, ui: &Ui, index: usize, width: f32) -> Laid {
        let p = palette(ui);
        let zoom = self.zoom;
        let block = &self.article.blocks[index];
        let previous = index
            .checked_sub(1)
            .map(|index| &self.article.blocks[index]);
        let is_table = |block: &Block| matches!(block.kind, Kind::Row { is_head: false, .. });
        let gap = match (block.gap, block.kind) {
            _ if previous.is_none() => 4.0,
            (Gap::None, _) => 0.0,
            _ if is_table(block) => 0.0,
            (Gap::Small, _) => 4.0,
            (Gap::Usual, Kind::Heading(1..=3)) => 24.0,
            (Gap::Usual, _) => 12.0,
        } * zoom;
        let left = indent(&block.inside, zoom);
        let room = (width - left).max(80.0);
        let columns = match block.kind {
            Kind::Row { table, .. } => {
                let table = &self.article.tables[table];
                columns(&wanted(ui, &self.article.text, table, zoom), room)
            }
            _ => Vec::new(),
        };
        let next = self.article.blocks.get(index + 1);
        let (above, below) = match block.kind {
            Kind::Code => {
                let is_end = next.is_none_or(|next| next.gap != Gap::None);
                let edge = |is_there| if is_there { EDGE } else { 0.0 };
                (edge(block.gap != Gap::None), edge(is_end))
            }
            Kind::Heading(1 | 2) => (0.0, 6.0),
            Kind::Line => (0.0, 2.0),
            Kind::Row { .. } => (PADDING.y, PADDING.y),
            _ => (0.0, 0.0),
        };
        let (above, below) = (above * zoom, below * zoom);
        let lead = match block.kind {
            Kind::Code => 0.0,
            kind => {
                let font = self.format(block, Style::default(), p).font_id;
                let height = ui.fonts_mut(|fonts| fonts.row_height(&font));
                ((line_height(kind, zoom) - height) / 2.0).round()
            }
        };
        let mut cells = Vec::new();
        let mut x = left;
        for (index, cell) in block.cells.iter().enumerate() {
            if block.kind == Kind::Line {
                break;
            }
            let mut job = LayoutJob::default();
            let mut add = |part: Range<usize>, format: TextFormat| {
                let text = self.article.text[part].replace('\t', TAB);
                job.append(&text, 0.0, format);
            };
            for span in &cell.spans {
                let format = self.format(block, span.style, p);
                let mut from = span.range.start;
                if block.kind == Kind::Code {
                    for (range, kind) in self.pieces(&span.range) {
                        let start = range.start.max(from);
                        let end = range.end.min(span.range.end);
                        if start < end {
                            add(from..start, format.clone());
                            let color = kind.color(p);
                            add(
                                start..end,
                                TextFormat {
                                    color,
                                    ..format.clone()
                                },
                            );
                            from = end;
                        }
                    }
                }
                add(from..span.range.end, format);
            }
            if job.is_empty() {
                // It is as high as others.
                job.append("", 0.0, self.format(block, Style::default(), p));
            }
            let column = columns.get(index).copied();
            let (edge, room) = match (block.kind, column) {
                (Kind::Code, _) => (EDGE * zoom, room),
                (_, Some(column)) => (PADDING.x * zoom, column),
                _ => (0.0, room),
            };
            let room = room - 2.0 * edge;
            job.wrap.max_width = room;
            job.wrap.break_anywhere = block.kind == Kind::Code;
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let side = match block.kind {
                Kind::Row { table, .. } => {
                    let sides = &self.article.tables[table].sides;
                    f32::from(sides.get(index).copied().unwrap_or(0)) / 2.0
                }
                _ => 0.0,
            };
            let free = (room - galley.size().x).max(0.0);
            cells.push(Lines {
                left: x,
                corner: vec2(x + edge + free * side, gap + above + lead),
                lead,
                galley,
            });
            x += column.unwrap_or(0.0);
        }
        let highest = cells.iter().map(|lines| lines.galley.size().y);
        let content = match block.kind {
            Kind::Line => 1.0,
            _ => highest.fold(line_height(block.kind, zoom), f32::max),
        };
        Laid {
            gap,
            height: gap + above + content + below,
            left,
            cells,
            columns,
        }
    }

    fn height(&mut self, ui: &Ui, index: usize) -> f32 {
        if let Some(height) = self.heights[index] {
            return height;
        }
        let height = self.lay(ui, index, self.width).height;
        self.heights[index] = Some(height);
        height
    }

    /// The byte that is about at a place in a block.
    fn byte(&mut self, ui: &Ui, (index, offset): (usize, f32)) -> usize {
        let blocks = &self.article.blocks;
        let Some(start) = blocks.get(index).map(|block| block.start) else {
            return 0;
        };
        let next = blocks.get(index + 1).map(|block| block.start);
        let length = next.unwrap_or(self.article.text.len()) - start;
        let part = offset / self.height(ui, index);
        start + (length as f32 * part.clamp(0.0, 1.0)) as usize
    }

    /// Makes sure that the top is inside of its block.
    fn tidy(&mut self, ui: &Ui, (mut index, mut offset): (usize, f32)) -> (usize, f32) {
        while offset < 0.0 && index > 0 {
            index -= 1;
            offset += self.height(ui, index);
        }
        while index + 1 < self.article.blocks.len() && offset >= self.height(ui, index) {
            offset -= self.height(ui, index);
            index += 1;
        }
        (index, offset.max(0.0))
    }

    /// Moves to where the user wants to be. Returns the last place for the top.
    fn settle(&mut self, ui: &Ui, area: Rect) -> (usize, f32) {
        let end = self.article.blocks.len() - 1;
        let bottom = self.height(ui, end) + 16.0;
        let last = match self.tidy(ui, (end, bottom - area.height())) {
            // Everything fits.
            (0, offset) if offset <= 0.0 => (0, 0.0),
            last => last,
        };
        if let Some(goal) = self.goal.take() {
            let top = match goal {
                Goal::Start => (0, 0.0),
                Goal::End => last,
                Goal::At(byte) => {
                    let index = self.article.block_at(byte);
                    let start = self.article.blocks[index].start;
                    let next = self.article.blocks.get(index + 1).map(|block| block.start);
                    let length = next.unwrap_or(self.article.text.len()) - start;
                    let part = (byte - start) as f32 / length.max(1) as f32;
                    (index, part * self.height(ui, index))
                }
                Goal::Around(byte) => {
                    let index = self.article.block_at(byte);
                    (index, self.above(ui, index, byte) - 60.0 * self.zoom)
                }
            };
            self.top = self.tidy(ui, top);
        }
        let steps = std::mem::take(&mut self.steps);
        self.top = self.tidy(ui, (self.top.0, self.top.1 + steps));
        if self.top > last {
            self.top = last;
        }
        last
    }

    /// How far a byte is below the beginning of its block.
    fn above(&self, ui: &Ui, index: usize, byte: usize) -> f32 {
        let laid = self.lay(ui, index, self.width);
        let block = &self.article.blocks[index];
        let mut cells = laid.cells.iter().zip(&block.cells);
        let cell = cells.find(|(_, cell)| byte <= cell.range.end);
        cell.map_or(0.0, |(lines, cell)| {
            let at = byte.saturating_sub(cell.range.start);
            let shown = shown_before(&self.article.text[cell.range.clone()], at);
            let place = lines.galley.pos_from_cursor(CCursor::new(shown));
            lines.corner.y + place.min.y
        })
    }

    /// Also returns an address if the user clicked it.
    pub fn show(&mut self, ui: &mut Ui) -> (Response, Option<String>) {
        if self.article.blocks.is_empty() {
            let area = ui.available_rect_before_wrap();
            let id = ui.id().with("article");
            return (ui.interact(area, id, Sense::CLICK), None);
        }
        let whole = ui.available_rect_before_wrap();
        let look = Look::of(ui);
        let width = (whole.width() - 40.0).clamp(80.0, WIDEST * look.zoom);
        if (width, look.zoom, look.row) != (self.width, self.zoom, self.row) {
            // The same text stays at the top.
            if self.goal.is_none() && self.top != (0, 0.0) {
                self.goal = Some(Goal::At(self.byte(ui, self.top)));
            }
            (self.width, self.zoom, self.row) = (width, look.zoom, look.row);
            self.heights.fill(None);
        }
        let last = self.settle(ui, whole);
        let bottom = self.tidy(ui, (self.top.0, self.top.1 + whole.height()));
        let old = self.byte(ui, self.top) as u64;
        let visible = self.byte(ui, bottom) as u64 - old;
        let mut at = old;
        let last_byte = match last {
            (0, 0.0) => 0,
            last => self.byte(ui, last).max(1) as u64,
        };
        let visible = visible.max(1) as f32;
        let (area, rows) = places(ui, &mut self.rest, &mut at, visible, last_byte, 1.0);
        if at != old {
            self.goal = Some(match at {
                _ if at >= last_byte => Goal::End,
                _ => Goal::At(at as usize),
            });
        }
        self.steps += rows as f32;
        self.settle(ui, whole);

        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        let ui = &mut ui;
        let left = area.left() + ((area.width() - width) / 2.0).max(0.0);
        let article = self.article.clone();
        let mut blocks = Vec::new();
        let mut y = area.top() - self.top.1;
        for (index, block) in article.blocks.iter().enumerate().skip(self.top.0) {
            if y > area.bottom() {
                break;
            }
            let laid = self.lay(ui, index, width);
            let corner = pos2(left, y);
            y += laid.height;
            let previous = index.checked_sub(1).map(|index| &article.blocks[index]);
            let next = article.blocks.get(index + 1);
            name(ui, &article, block, &laid, corner);
            decorate(ui, block, previous, next, &laid, corner, (width, self.zoom));
            blocks.push(Placed {
                block,
                laid,
                corner,
            });
        }
        let screen = OnScreen {
            article: &article,
            blocks,
        };
        let sense = Sense::CLICK | Sense::DRAG;
        let response = ui.interact(area, ui.id().with("article"), sense);
        let had_menu = Popup::is_any_open(ui.ctx());
        let (_, rows) = self.selection.follow(ui, &response, &screen);
        self.steps += rows as f32 * self.row;
        if let Some(place) = self.selection.line() {
            let block = &article.blocks[article.block_at(place as usize)];
            if let (Some(first), Some(last)) = (block.cells.first(), block.cells.last()) {
                let line = first.range.start as u64..last.range.end as u64;
                self.selection.set(line);
                ui.ctx().request_repaint();
            }
        }
        let selected = self.selection.range();
        let selected = selected.start as usize..selected.end as usize;
        for placed in &screen.blocks {
            self.paint(ui, placed, &selected);
        }

        let mut address = None;
        let mut response = response;
        let pointer = response.hover_pos().filter(|_| !had_menu);
        if let Some(link) = pointer.and_then(|pointer| screen.link(pointer)) {
            let target = article.target(link);
            if target != Target::Nothing {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if response.clicked() && selected.is_empty() {
                match target {
                    Target::Outside(outside) => address = Some(outside),
                    Target::Block(block) => {
                        self.goal = Some(Goal::At(article.blocks[block].start));
                        ui.ctx().request_repaint();
                    }
                    Target::Nothing => {}
                }
            }
            let shown: String = article.links[link as usize].chars().take(300).collect();
            response = response.on_hover_text_at_pointer(shown);
        }
        (response, address)
    }

    fn paint(&self, ui: &Ui, placed: &Placed, selected: &Range<usize>) {
        let text = &self.article.text;
        let cells = placed.laid.cells.iter().zip(&placed.block.cells);
        let p = palette(ui);
        for (lines, cell) in cells {
            let galley = &lines.galley;
            let start = placed.corner + lines.corner;
            let above = start - vec2(0.0, lines.lead);
            let whole = &text[cell.range.clone()];
            let mark = |part: &Range<usize>, inset: f32, color| {
                let at = |byte: usize| byte.clamp(cell.range.start, cell.range.end);
                let (from, to) = (at(part.start), at(part.end));
                if from < to {
                    let shown = |byte: usize| shown_before(whole, byte - cell.range.start);
                    let part = shown(from)..shown(to);
                    paint_part(ui, galley, above, part, vec2(0.0, inset), color);
                }
            };
            for span in &cell.spans {
                if span.style.is_code {
                    mark(&span.range, 2.0 * self.zoom, p.raised);
                }
            }
            if let Some(found) = &self.found {
                mark(found, 0.0, p.accent.gamma_multiply(0.45));
            }
            mark(selected, 0.0, ui.visuals().selection.bg_fill);
            ui.painter().galley(start, galley.clone(), p.text);
            // The fonts of most computers have no strong characters for such scripts.
            let is_thin = |span: &Span| {
                let is_strong = span.style.is_strong || is_heading(placed.block);
                is_strong && text[span.range.clone()].contains(is_dense)
            };
            if cell.spans.iter().any(is_thin) {
                self.paint_again(ui, placed.block, cell, galley, start);
            }
        }
    }

    /// Makes strong characters thicker by drawing them twice.
    fn paint_again(&self, ui: &Ui, block: &Block, cell: &Cell, galley: &Galley, start: Pos2) {
        let p = palette(ui);
        let mut job = LayoutJob::default();
        for span in &cell.spans {
            let mut format = self.format(block, span.style, p);
            if !is_heading(block) && !span.style.is_strong {
                format.color = egui::Color32::TRANSPARENT;
                format.strikethrough = Stroke::NONE;
            }
            let text = self.article.text[span.range.clone()].replace('\t', TAB);
            job.append(&text, 0.0, format);
        }
        job.wrap = galley.job.wrap.clone();
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        ui.painter().galley(
            start + vec2(size_of(block.kind, self.zoom) * 0.035, 0.0),
            galley,
            p.text,
        );
    }
}

/// Tells the harness and screen readers what is there.
fn name(ui: &Ui, article: &Article, block: &Block, laid: &Laid, corner: Pos2) {
    let mut start = block.start;
    for (index, (lines, cell)) in laid.cells.iter().zip(&block.cells).enumerate() {
        let place = Rect::from_min_size(corner + lines.corner, lines.galley.size());
        let id = ui.id().with(("cell", block.start, index));
        let text = article.text[start..cell.range.end].trim();
        let label = || WidgetInfo::labeled(WidgetType::Label, true, text);
        ui.interact(place, id, Sense::empty()).widget_info(label);
        start = cell.range.end;
    }
}

/// Draws everything of a block except its text.
fn decorate(
    ui: &Ui,
    block: &Block,
    previous: Option<&Block>,
    next: Option<&Block>,
    laid: &Laid,
    corner: Pos2,
    (width, zoom): (f32, f32),
) {
    let p = palette(ui);
    let painter = ui.painter();
    let top = corner.y + laid.gap;
    let bottom = corner.y + laid.height;
    let (left, right) = (corner.x + laid.left, corner.x + width);
    for (depth, inside) in block.inside.iter().enumerate() {
        if *inside == Inside::Quote {
            let x = corner.x + indent(&block.inside[..depth], zoom) + 2.0 * zoom;
            let outside = &block.inside[..=depth];
            let goes_on = previous.is_some_and(|other| other.inside.starts_with(outside));
            let from = if goes_on { corner.y } else { top };
            painter.vline(x, from..=bottom, Stroke::new(3.0 * zoom, p.border));
        }
    }
    let line = Stroke::new(1.0_f32, p.border);
    match block.kind {
        Kind::Code => {
            let round = |is_there: bool| if is_there { 6 } else { 0 };
            let (first, last) = (
                round(block.gap != Gap::None),
                round(next.is_none_or(|next| next.gap != Gap::None)),
            );
            let corners = CornerRadius {
                nw: first,
                ne: first,
                sw: last,
                se: last,
            };
            let place = Rect::from_x_y_ranges(left..=right, top..=bottom);
            painter.rect_filled(place, corners, p.raised);
        }
        Kind::Heading(1 | 2) => _ = painter.hline(left..=right, bottom - 1.0, line),
        Kind::Line => _ = painter.hline(left..=right, top, Stroke::new(2.0_f32, p.border)),
        Kind::Row { is_head, .. } => {
            let mut x = left;
            for column in &laid.columns {
                let place = Rect::from_x_y_ranges(x..=x + column, top..=bottom);
                let color = if is_head { p.raised } else { p.surface };
                painter.rect(place, 0.0, color, line, StrokeKind::Middle);
                x += column;
            }
        }
        _ => {}
    }
    // Next to the middle of the first line.
    let middle = laid.cells.first().map_or(top, |lines| {
        let row = lines.galley.rows.first().map_or(0.0, |row| row.size.y);
        corner.y + lines.corner.y - lines.lead + row / 2.0
    });
    let lists = block
        .inside
        .iter()
        .filter(|inside| **inside == Inside::List);
    match &block.mark {
        Some(Mark::Dot) => {
            let (center, radius) = (pos2(left - 12.0 * zoom, middle), 2.5 * zoom);
            match lists.count() % 2 {
                1 => _ = painter.circle_filled(center, radius, p.dim),
                _ => _ = painter.circle_stroke(center, radius, Stroke::new(zoom, p.dim)),
            }
        }
        Some(Mark::Number(number)) => {
            let place = pos2(left - 6.0 * zoom, middle);
            let font = FontId::proportional(SIZE * zoom);
            painter.text(place, Align2::RIGHT_CENTER, number, font, p.dim);
        }
        Some(Mark::Task(is_done)) => {
            let (glyph, color) = match is_done {
                true => (icon::CHECK_SQUARE, p.accent_text),
                false => (icon::SQUARE, p.dim),
            };
            let place = pos2(left - 4.0 * zoom, middle);
            let font = FontId::proportional(17.0 * zoom);
            painter.text(place, Align2::RIGHT_CENTER, glyph, font, color);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_with_little_text_get_what_they_need() {
        assert_eq!(columns(&[40.0, 100.0], 800.0), [40.0, 100.0]);
        assert_eq!(columns(&[40.0, 900.0, 5000.0], 800.0), [40.0, 380.0, 380.0]);
        assert_eq!(columns(&[300.0, 5000.0, 10.0], 800.0), [300.0, 490.0, 10.0]);
        assert_eq!(columns(&[90.0; 100], 800.0), [50.0; 100]);
        assert!(columns(&[], 800.0).is_empty());
    }
}
