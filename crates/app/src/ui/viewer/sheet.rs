//! A file as text, document, bytes or picture.

use super::{
    article::Paper,
    bytes::Bytes,
    long::Long,
    rows::{Drawn, Frame, Row, add, columns, draw, waiting},
    select::{self, Choice, MOST, Selection, Text},
};
use crate::{
    app::Act,
    background::{Task, Wish},
    content::{self, BLOCK, ENCODINGS, Way},
    copying::{self, Quiet},
    format,
    i18n::{fill, t},
    long_text::LongText,
    markdown::{self, Article, is_markdown},
    picture::{
        self, is_picture,
        reading::{self, Problem, Request, room_for_drawing},
        room::{AHEAD, Rank, Urgency, room},
        svg::Drawing,
    },
    syntax::Colors,
    theme::palette,
    ui::{
        colored::{parts, syntaxes},
        failure, name_list,
        scroll::Scroll,
        zoom::{self, Zoom},
    },
    words::Words,
};
use egui::{
    Color32, ColorImage, ComboBox, Context, Mesh, Rect, Response, ScrollArea, Sense, TextureHandle,
    TextureOptions, Ui, Vec2, WidgetInfo, WidgetType, text::LayoutJob, vec2,
};
use ferro_core::{Location, encoding::is_binary, seek::Wanted};
use ferro_memory::Doing;
use ferro_vfs::{Entry, Need, Result, VfsError};
use image::ImageError;
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// Larger texts are not kept in memory as a whole.
const TEXT_LIMIT: u64 = 32 << 20;
/// Drawings become blurred if they are shown larger than this.
const DRAWING: u32 = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Mode {
    Text,
    /// Text with headings, lists and so on.
    Document,
    Bytes,
    Picture,
}

/// Something that is fetched when it is first looked at.
enum Part<T> {
    Unknown,
    Loading(Task<T>),
    Ready(T),
    Failed(VfsError),
}

impl<T: Send + 'static> Part<T> {
    fn poll(&mut self) {
        if let Part::Loading(task) = self
            && let Some(result) = task.poll()
        {
            *self = match result {
                Ok(value) => Part::Ready(value),
                Err(error) => Part::Failed(error),
            };
        }
    }
}

/// A text on the screen.
enum Reading {
    Short(content::Text),
    Long(Box<Long>),
}

/// What the first look at a file has told.
struct Look {
    /// `None` if it is no text.
    text: Option<Reading>,
    size: u64,
    /// The first block.
    start: Vec<u8>,
}

/// A row of a text that is in memory. Places are bytes of the text.
struct Placed<'a> {
    text: &'a str,
    start: u64,
    next: u64,
}

impl Row for Placed<'_> {
    fn text(&self) -> &str {
        self.text
    }

    fn place(&self, at: usize) -> u64 {
        self.start + at as u64
    }

    fn part(&self, places: &Range<u64>) -> Range<usize> {
        let at = |place: u64| place.saturating_sub(self.start).min(self.text.len() as u64);
        at(places.start) as usize..at(places.end) as usize
    }

    fn next(&self) -> u64 {
        self.next
    }
}

struct Picture {
    contents: Contents,
    /// Before it was made smaller to fit into the memory of the graphics card.
    size: [f32; 2],
}

enum Contents {
    /// Until the graphics card has them.
    Pixels(ColorImage),
    /// Is drawn as large as it is shown.
    Drawing(Arc<Drawing>),
}

/// What is on the screen of a picture.
struct Shown {
    texture: TextureHandle,
    is_transparent: bool,
}

impl Shown {
    fn new(context: &Context, image: ColorImage) -> Self {
        Self {
            is_transparent: image.pixels.iter().any(|pixel| !pixel.is_opaque()),
            texture: context.load_texture("picture", image, TextureOptions::LINEAR),
        }
    }
}

/// One file with what was read of it so far.
pub struct Sheet {
    place: Location,
    entry: Entry,
    /// `None` until the start of the file is known.
    mode: Option<Mode>,
    /// Finds out what the file is.
    look: Option<Task<Look>>,
    /// How far it is to the file in an archive.
    way: Way,
    text: Part<Reading>,
    /// As soon as there is a text. Long ones have none.
    colors: Option<Colors>,
    document: Part<Paper>,
    bytes: Bytes,
    picture: Part<Picture>,
    shown: Option<Shown>,
    /// The longer side of the drawing in pixels, and the task that makes it.
    drawn: u32,
    drawing: Option<Task<ColorImage>>,
    /// Factor from pixels to points. `None` fits the picture into the window.
    zoom: Option<f32>,
    /// How much the user wants to change it.
    zoom_steps: i32,
    text_rows: Scroll,
    /// The part of the text that was looked for.
    found: Option<Range<usize>>,
    /// Of a text in memory. Longer ones have their own.
    selection: Selection,
    /// Gets what is selected but not in memory.
    copying: Option<Task<String>>,
    /// Why something could not be copied.
    problem: Option<String>,
    /// Nothing is read before this, as the user may only pass by.
    start: Instant,
    manner: Manner,
    /// Pictures that the user looks at come before others.
    urgency: Urgency,
    was_too_early: Arc<AtomicBool>,
}

/// How large a file is now. Lists tell this less exactly while something is still written:
/// the ones of Windows are behind until the file is closed. Asking a server costs too much.
fn size_now(place: &Location, listed: u64) -> u64 {
    match place.fs.native_path(&place.path) {
        Some(_) => place.fs.stat(&place.path).map_or(listed, |now| now.size),
        None => listed,
    }
}

fn broken(error: ImageError) -> VfsError {
    VfsError::other(error.to_string())
}

fn largest_texture(ui: &Ui) -> u32 {
    match ui.input(|input| input.max_texture_side) {
        // Without OpenGL, this is there for characters. Pictures of that size take more
        // memory and twice the time. Graphics cards with the same limit are not better.
        egui_software_backend::MAX_TEXTURE_SIDE => 2048,
        largest => largest as u32,
    }
}

/// What is seen through a transparent picture. Neither black nor white disappears on it.
fn squares(ui: &Ui, place: Rect) {
    const SIDE: f32 = 12.0;
    let seen = place.intersect(ui.clip_rect());
    let mut mesh = Mesh::default();
    mesh.add_colored_rect(seen, Color32::from_gray(0xc8));
    let index = |at: f32| (at / SIDE).floor() as i32;
    let (from, to) = (seen.min - place.min, seen.max - place.min);
    for row in index(from.y)..=index(to.y) {
        for column in index(from.x)..=index(to.x) {
            if (row + column) % 2 == 0 {
                let corner = place.min + vec2(column as f32, row as f32) * SIDE;
                let square = Rect::from_min_size(corner, Vec2::splat(SIDE)).intersect(seen);
                mesh.add_colored_rect(square, Color32::from_gray(0xb0));
            }
        }
    }
    ui.painter().add(mesh);
}

/// How a file is read.
#[derive(Clone, Copy)]
struct Manner {
    /// Whether the user wants to see this file, and can be asked for passwords.
    asks: bool,
    /// Whether an archive with this file is only copied to this computer if it is small.
    is_quiet: bool,
}

impl Manner {
    /// Opens the archive with a file if there is one. What this returns has to exist while
    /// the file is read.
    fn get_ready(self, place: &Location, wish: &Wish) -> Result<Option<Quiet>> {
        let quiet = self.is_quiet.then(copying::quietly);
        if self.asks {
            place.fs.prepare(Need::Contents, wish.stop())?;
        }
        Ok(quiet)
    }
}

/// Reads a file as text, but only the first block if it is none. The user may say that it is.
fn read(
    place: &Location,
    entry: &Entry,
    manner: Manner,
    is_said: bool,
    wish: &Wish,
    progress: &dyn Fn(u64, u64),
) -> Result<Look> {
    let _quiet = manner.get_ready(place, wish)?;
    let size = size_now(place, entry.size);
    let stop = || wish.is_gone();
    let file = place.read_until(0, &stop)?.telling(progress);
    let is_text = |data: &[u8]| is_said || !is_binary(data);
    let is_short = size <= TEXT_LIMIT;
    let is_wanted = |data: &[u8]| is_short && is_text(data);
    let (data, is_complete) = content::read_start(file, TEXT_LIMIT, is_wanted)?;
    let start = data[..data.len().min(BLOCK as usize)].to_vec();
    let text = is_text(&data).then(|| {
        if is_short {
            return Reading::Short(content::Text::new(data, is_complete, None));
        }
        let text = LongText::new(place.clone(), size, &start, None);
        Reading::Long(Box::new(Long::new(place.clone(), entry, text, &start)))
    });
    Ok(Look { text, size, start })
}

impl Sheet {
    /// Waits for a moment before the file is read. If it does not have to wait, the user
    /// wants to see this file, and can be asked questions.
    pub fn new(place: Location, entry: Entry, wait: Duration) -> Self {
        Self {
            bytes: Bytes::new(place.clone(), &entry),
            mode: is_picture(&entry).then_some(Mode::Picture),
            place,
            entry,
            look: None,
            way: Way::default(),
            text: Part::Unknown,
            colors: None,
            document: Part::Unknown,
            picture: Part::Unknown,
            shown: None,
            drawn: 0,
            drawing: None,
            zoom: None,
            zoom_steps: 0,
            text_rows: Scroll::default(),
            found: None,
            selection: Selection::default(),
            copying: None,
            problem: None,
            start: Instant::now() + wait,
            manner: Manner {
                asks: wait.is_zero(),
                is_quiet: !wait.is_zero(),
            },
            urgency: Urgency::new(Rank::Shown),
            was_too_early: Arc::default(),
        }
    }

    /// One that the user may look at next.
    pub fn ahead(mut self) -> Self {
        self.urgency = Urgency::new(Rank::Ahead);
        self.quiet()
    }

    /// From now on, the user looks at it.
    pub fn look_at(&mut self) {
        self.urgency.raise();
    }

    /// Whether the picture was too large to read it before anybody looks at it.
    pub fn was_too_early(&self) -> bool {
        self.was_too_early.load(Relaxed)
    }

    /// Whether a picture that was read is too large to keep it for when the user comes back.
    pub fn is_large(&self) -> bool {
        let bytes = |shown: &Shown| shown.texture.byte_size() as u64;
        self.shown.as_ref().map_or(0, bytes) > AHEAD
    }

    /// One that the user may only pass by, so nothing large is copied for it.
    pub fn quiet(mut self) -> Self {
        self.manner.is_quiet = true;
        self
    }

    /// How much has to be copied before anybody can read this, if nobody agreed yet.
    pub fn bytes_to_copy(&self) -> Option<u64> {
        let of_text = match &self.text {
            Part::Failed(error) => error.bytes_to_copy(),
            _ => None,
        };
        of_text.or(match &self.picture {
            Part::Failed(error) => error.bytes_to_copy(),
            _ => None,
        })
    }

    pub fn place(&self) -> &Location {
        &self.place
    }

    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    /// The ways to look at the file, with their names.
    pub fn modes(&self) -> Vec<(Mode, &'static str)> {
        let mut modes = vec![(Mode::Text, t().mode_text), (Mode::Bytes, t().mode_bytes)];
        if is_picture(&self.entry) {
            modes.insert(0, (Mode::Picture, t().mode_picture));
        }
        if self.is_document() {
            modes.insert(0, (Mode::Document, t().mode_document));
        }
        modes
    }

    fn is_document(&self) -> bool {
        is_markdown(&format::name(&self.entry)) && self.entry.size <= markdown::MOST
    }

    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    /// Looks at the file in another way, if it makes sense for this file.
    pub fn set_mode(&mut self, mode: Mode) {
        if self.modes().iter().any(|(possible, _)| *possible == mode) {
            self.mode = Some(mode);
        }
    }

    /// Begins to follow how far it is to the file.
    fn follow(&mut self, context: &Context) -> impl Fn(u64, u64) + use<> {
        self.way = Way::default();
        self.way.telling(context)
    }

    fn load_text(&mut self, ui: &Ui) {
        let (place, entry, manner) = (self.place.clone(), self.entry.clone(), self.manner);
        let progress = self.follow(ui.ctx());
        self.text = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            let look = read(&place, &entry, manner, true, wish, &progress)?;
            Ok(look.text.expect("the user said that it is a text"))
        }));
    }

    fn look(&mut self, ui: &Ui) {
        let (place, entry, manner) = (self.place.clone(), self.entry.clone(), self.manner);
        let progress = self.follow(ui.ctx());
        self.look = Some(Task::start_with(ui.ctx(), move |wish| {
            read(&place, &entry, manner, false, wish, &progress)
        }));
    }

    /// What it needs memory for.
    pub fn doing(&self) -> Doing {
        match self.mode {
            Some(Mode::Picture) => Doing::Pictures,
            _ => Doing::Viewing,
        }
    }

    pub fn load_picture(&mut self, ui: &Ui) {
        let _busy = ferro_memory::doing(Doing::Pictures);
        let (place, manner) = (self.place.clone(), self.manner);
        let largest = largest_texture(ui).min(8192);
        let (listed, urgency) = (self.entry.size, self.urgency.clone());
        let was_too_early = self.was_too_early.clone();
        let progress = self.follow(ui.ctx());
        self.picture = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            let _quiet = manner.get_ready(&place, wish)?;
            let is_gone = || wish.is_gone();
            let request = Request {
                largest,
                urgency: &urgency,
                most: u64::MAX,
                is_gone: &is_gone,
            };
            let open = || Ok(place.read_until(0, &is_gone)?.telling(&progress));
            let size = size_now(&place, listed);
            let loaded = reading::read(open, size, &request).inspect_err(|problem| {
                was_too_early.store(matches!(problem, Problem::TooEarly), Relaxed);
            })?;
            Ok(match &loaded.contents {
                reading::Contents::Pixels(picture) => Picture {
                    contents: Contents::Pixels(picture.colors()),
                    size: picture.size.map(|side| side as f32),
                },
                reading::Contents::Drawing(drawing) => Picture {
                    size: drawing.size(),
                    contents: Contents::Drawing(drawing.clone()),
                },
            })
        }));
    }

    pub fn is_loading(&self) -> bool {
        self.look.is_some()
            || matches!(self.text, Part::Loading(_))
            || matches!(self.document, Part::Loading(_))
            || matches!(self.picture, Part::Loading(_))
            || self.drawing.is_some()
            || self.bytes.is_loading()
            || self.long().is_some_and(Long::is_loading)
            || self.is_seeking()
            || self.copying.is_some()
            || Instant::now() < self.start
    }

    /// Whether the picture on the screen is going to change without the user.
    pub fn is_busy(&self) -> bool {
        self.is_loading()
            || self.long().is_some_and(Long::is_counting)
            || self.colors.as_ref().is_some_and(Colors::is_busy)
            || self.paper().is_some_and(Paper::is_busy)
    }

    /// The document if it is what the user looks at.
    fn paper(&self) -> Option<&Paper> {
        match (self.mode?, &self.document) {
            (Mode::Document, Part::Ready(paper)) => Some(paper),
            _ => None,
        }
    }

    fn paper_mut(&mut self) -> Option<&mut Paper> {
        match (self.mode?, &mut self.document) {
            (Mode::Document, Part::Ready(paper)) => Some(paper),
            _ => None,
        }
    }

    fn long(&self) -> Option<&Long> {
        match &self.text {
            Part::Ready(Reading::Long(long)) => Some(long),
            _ => None,
        }
    }

    fn long_mut(&mut self) -> Option<&mut Long> {
        match &mut self.text {
            Part::Ready(Reading::Long(long)) => Some(long),
            _ => None,
        }
    }

    pub fn has_picture(&self) -> bool {
        matches!(self.picture, Part::Ready(_))
    }

    pub fn poll(&mut self, ui: &Ui) {
        let wait = self.start.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ui.ctx().request_repaint_after(wait);
            return;
        }
        self.text.poll();
        self.document.poll();
        self.bytes.poll();
        self.picture.poll();
        if let Some(result) = self.copying.as_ref().and_then(Task::poll) {
            self.copying = None;
            match result {
                Ok(text) => select::put(ui.ctx(), &text),
                Err(error) => self.problem = Some(format::error(&error)),
            }
        }
        if let Some(result) = self.drawing.as_ref().and_then(Task::poll) {
            self.drawing = None;
            match result {
                Ok(image) => self.shown = Some(Shown::new(ui.ctx(), image)),
                // The one that is there has fewer pixels, but it is a picture.
                Err(_) if self.shown.is_some() => {}
                Err(error) => self.picture = Part::Failed(error),
            }
        }
        if self.mode.is_some() {
            // The user did not wait for the answer.
            self.look = None;
        } else if let Some(look) = &self.look {
            if let Some(result) = look.poll() {
                self.look = None;
                if let Ok(look) = &result {
                    self.bytes.know(&look.start, look.size);
                }
                self.mode = Some(match result.map(|look| look.text) {
                    Ok(None) => Mode::Bytes,
                    Ok(Some(text)) => {
                        self.text = Part::Ready(text);
                        match self.is_document() {
                            true => Mode::Document,
                            false => Mode::Text,
                        }
                    }
                    Err(error) => {
                        self.text = Part::Failed(error);
                        Mode::Text
                    }
                });
            }
        } else {
            self.look(ui);
        }
        // Reading a large file from far away takes too long to do it unasked.
        let is_near = self.place.fs.native_path(&self.place.path).is_some();
        if let Some(long) = self.long_mut() {
            long.poll(ui.ctx());
            if is_near {
                long.count(ui.ctx());
            }
        }
        if let Part::Ready(Reading::Short(text)) = &self.text {
            if self.mode == Some(Mode::Text) && self.colors.is_none() {
                let name = format::name(&self.entry);
                self.colors = Some(Colors::new(ui.ctx(), &name, text.whole()));
            }
            if self.mode == Some(Mode::Document) && matches!(self.document, Part::Unknown) {
                let source = text.whole().to_owned();
                let task = Task::start(ui.ctx(), move || Ok(Paper::new(Article::read(&source))));
                self.document = Part::Loading(task);
            }
        }
        if let Some(paper) = self.paper_mut() {
            paper.poll(ui.ctx());
        }
        match self.mode {
            Some(Mode::Text | Mode::Document) if matches!(self.text, Part::Unknown) => {
                self.load_text(ui);
            }
            Some(Mode::Picture) if matches!(self.picture, Part::Unknown) => self.load_picture(ui),
            _ => {}
        }
    }

    pub fn scroll(&mut self, rows: i64) {
        if self.mode == Some(Mode::Text)
            && let Some(long) = self.long_mut()
        {
            return long.scroll(rows);
        }
        if let Some(paper) = self.paper_mut() {
            return paper.scroll(rows);
        }
        // The end is known where the rows are drawn.
        match self.mode {
            Some(Mode::Bytes) => self.bytes.scroll(rows),
            Some(Mode::Document) => {}
            _ => self.text_rows.top = self.text_rows.top.saturating_add_signed(rows),
        }
    }

    /// Goes to the next place with these words. Returns `None` if there is no text to look
    /// into, or if it takes a while.
    pub fn find(&mut self, words: Words, backwards: bool, context: &Context) -> Option<bool> {
        if self.mode == Some(Mode::Document) {
            return Some(self.paper_mut()?.find(&words, backwards));
        }
        let text = match &mut self.text {
            Part::Ready(Reading::Short(text)) => text,
            Part::Ready(Reading::Long(long)) => {
                long.seek(words, backwards, context);
                return None;
            }
            _ => return None,
        };
        let from = match &self.found {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => {
                text.range(self.text_rows.top.min(text.rows.len() as u64 - 1) as usize)
                    .start
            }
        };
        self.found = words.find(text.whole(), from, backwards);
        self.reveal();
        Some(self.found.is_some())
    }

    fn reveal(&mut self) {
        if let (Part::Ready(Reading::Short(text)), Some(found)) = (&self.text, &self.found) {
            // Some lines above it help to understand it.
            self.text_rows.top = text.row_at(found.start).saturating_sub(4) as u64;
        }
    }

    /// Looks for bytes in the whole file, which can take a while.
    pub fn seek(&mut self, wanted: Wanted, backwards: bool, context: &Context) {
        self.bytes.seek(wanted, backwards, context);
    }

    pub fn is_seeking(&self) -> bool {
        self.bytes.is_seeking() || self.long().is_some_and(Long::is_seeking)
    }

    /// Whether something was found, once, as soon as this is known.
    pub fn take_answer(&mut self) -> Option<Result<bool>> {
        if self.bytes.is_seeking() {
            return self.bytes.take_answer();
        }
        self.long_mut()?.take_answer()
    }

    /// Nobody waits for what is looked for anymore.
    pub fn stop_seeking(&mut self) {
        self.bytes.stop_seeking();
        if let Some(long) = self.long_mut() {
            long.stop_seeking();
        }
    }

    /// Goes to a line of a text or to a position in a file. Returns whether it is one.
    pub fn go_to(&mut self, place: &str, context: &Context) -> bool {
        if self.mode == Some(Mode::Bytes) {
            return self.bytes.go_to(place);
        }
        let Ok(number) = place.parse::<u32>() else {
            return false;
        };
        // A document has no lines.
        if self.mode == Some(Mode::Document) {
            self.mode = Some(Mode::Text);
        }
        let text = match &mut self.text {
            Part::Ready(Reading::Short(text)) => text,
            Part::Ready(Reading::Long(long)) => {
                long.go_to(number.into(), context);
                return true;
            }
            _ => return false,
        };
        let mut rows = text.rows.iter().enumerate().rev();
        let is_line = |row: &content::Row| row.number.is_some_and(|other| other <= number);
        let index = rows
            .find(|(_, row)| is_line(row))
            .map_or(0, |(index, _)| index);
        self.found = Some(text.range(index));
        self.reveal();
        true
    }

    /// Lets the user choose the encoding of a text.
    pub fn encodings(&mut self, ui: &mut Ui) {
        let known = match &self.text {
            Part::Ready(Reading::Short(text)) => text.encoding,
            Part::Ready(Reading::Long(long)) => long.encoding(),
            _ => return,
        };
        let mut encoding = known;
        let shown = ComboBox::from_id_salt("encoding")
            .selected_text(encoding.name())
            .show_ui(ui, |ui| {
                for choice in ENCODINGS {
                    ui.selectable_value(&mut encoding, *choice, choice.name());
                }
            });
        name_list(&shown.response, t().encoding, known.name());
        shown.response.on_hover_text(t().encoding);
        if encoding == known {
            return;
        }
        match &mut self.text {
            Part::Ready(Reading::Short(text)) => {
                let data = std::mem::take(&mut text.data);
                *text = content::Text::new(data, text.is_complete, Some(encoding));
                if let Some(colors) = &self.colors {
                    colors.set_text(text.whole());
                }
                self.document = Part::Unknown;
                self.found = None;
                self.selection = Selection::default();
            }
            Part::Ready(Reading::Long(long)) => long.set_encoding(encoding, ui.ctx()),
            _ => {}
        }
    }

    /// Lets the user choose the syntax of a text.
    pub fn syntaxes(&mut self, ui: &mut Ui) {
        if let Some(colors) = &self.colors {
            syntaxes(ui, "viewer-syntax", colors);
        }
    }

    /// Makes what is shown larger or smaller. All texts have the same zoom, but every
    /// picture has its own.
    pub fn zoom(&mut self, zoom: Zoom, acts: &mut Vec<Act>) {
        match (self.mode, zoom) {
            (Some(Mode::Picture), Zoom::By(steps)) => self.zoom_steps += steps,
            (Some(Mode::Picture), Zoom::To(zoom)) => self.zoom = Some(zoom),
            _ => acts.push(Act::ZoomTexts(zoom)),
        }
    }

    pub fn sizes(&mut self, ui: &mut Ui) {
        if ui
            .selectable_label(self.zoom == Some(1.0), "100 %")
            .clicked()
        {
            self.zoom = Some(1.0);
        }
        if ui.selectable_label(self.zoom.is_none(), t().fit).clicked() {
            self.zoom = None;
        }
    }

    /// How far the way to what the user wants to see is done, if it is a long one.
    fn percent(&self) -> Option<u8> {
        let is_on_the_way = match (self.mode, &self.text, &self.picture) {
            (None, ..) => true,
            (Some(Mode::Bytes), ..) => return self.bytes.percent(),
            (Some(Mode::Picture), _, picture) => matches!(picture, Part::Loading(_)),
            (_, Part::Ready(Reading::Long(long)), _) => return long.percent(),
            (_, text, _) => matches!(text, Part::Loading(_)),
        };
        self.way.percent().filter(|_| is_on_the_way)
    }

    /// What there is to say about the file.
    pub fn facts(&self) -> Vec<String> {
        let mut facts = vec![format::size(self.bytes.size)];
        if self.copying.is_some() {
            facts.insert(0, t().copying_text.to_owned());
        }
        match (self.mode, &self.text, &self.picture) {
            (Some(Mode::Text), Part::Ready(Reading::Long(long)), _) => facts.extend(long.facts()),
            (Some(Mode::Text), Part::Ready(Reading::Short(text)), _) => {
                let lines = text.rows.iter().filter_map(|row| row.number).next_back();
                facts.push(fill(t().lines, &[&lines.unwrap_or(0)]));
                if !text.is_complete {
                    facts.push(fill(t().only_start, &[&(TEXT_LIMIT >> 20)]));
                }
            }
            (Some(Mode::Picture), _, Part::Ready(picture)) => {
                let [width, height] = picture.size.map(f32::round);
                facts.push(format!("{width} × {height}"));
            }
            _ => {}
        }
        facts
    }

    pub fn body(&mut self, ui: &mut Ui, wrap: bool, acts: &mut Vec<Act>) {
        if let Some(zoom) = zoom::wheel(ui, ui.available_rect_before_wrap()) {
            self.zoom(zoom, acts);
        }
        self.contents(ui, wrap, acts);
        if let Some(problem) = self.problem.take() {
            acts.push(Act::Complain(t().cannot_copy.to_owned(), problem));
        }
    }

    fn contents(&mut self, ui: &mut Ui, wrap: bool, acts: &mut Vec<Act>) {
        let problem = match (self.mode, &self.text, &self.picture) {
            (Some(Mode::Text | Mode::Document), Part::Failed(error), _) => Some(error),
            (Some(Mode::Text), Part::Ready(Reading::Long(long)), _) => long.error(),
            (Some(Mode::Picture), _, Part::Failed(error)) => Some(error),
            (Some(Mode::Bytes), ..) => self.bytes.error(),
            _ => None,
        };
        if let Some(error) = problem {
            return failure(ui, error, acts);
        }
        let response = match self.mode {
            Some(Mode::Text) => self.show_text(ui, wrap),
            Some(Mode::Document) => self.show_document(ui, acts),
            Some(Mode::Bytes) => self.bytes.show(ui),
            Some(Mode::Picture) => {
                self.show_picture(ui);
                None
            }
            None => {
                waiting(ui, ui.available_rect_before_wrap(), self.percent());
                None
            }
        };
        let (Some(response), Some((selected, whole))) = (response, self.amounts()) else {
            return;
        };
        match select::menu(&response, selected, whole) {
            Some(Choice::Copy) => self.copy(ui.ctx()),
            Some(Choice::All) => self.select_all(),
            None => {}
        }
    }

    /// How much text is selected, and how much there is, if there is something to select.
    fn amounts(&self) -> Option<(u64, u64)> {
        let amount = |places: Range<u64>| places.end - places.start;
        match (self.mode?, &self.text) {
            (Mode::Text, Part::Ready(Reading::Short(text))) => {
                let whole = text.whole().len() as u64;
                Some((amount(self.selection.range()), whole))
            }
            (Mode::Text, Part::Ready(Reading::Long(long))) => {
                Some((amount(long.selection.range()), amount(long.whole())))
            }
            (Mode::Bytes, _) => Some(self.bytes.amounts()),
            (Mode::Document, _) => {
                let paper = self.paper()?;
                Some((amount(paper.selection.range()), paper.text().len() as u64))
            }
            _ => None,
        }
    }

    /// Whether something is selected.
    pub fn has_selection(&self) -> bool {
        self.amounts().is_some_and(|(selected, _)| selected > 0)
    }

    pub fn select_all(&mut self) {
        let Some((_, whole)) = self.amounts() else {
            return;
        };
        if whole > MOST {
            self.problem = Some(select::too_much());
            return;
        }
        if let Some(paper) = self.paper_mut() {
            return paper.selection.set(0..whole);
        }
        match (self.mode, &mut self.text) {
            (Some(Mode::Bytes), _) => self.bytes.select_all(),
            (_, Part::Ready(Reading::Short(text))) => {
                self.selection.set(0..text.whole().len() as u64);
            }
            (_, Part::Ready(Reading::Long(long))) => long.selection.set(long.whole()),
            _ => {}
        }
    }

    /// Puts what is selected into the clipboard, as soon as it is here.
    pub fn copy(&mut self, context: &Context) {
        let Some((selected @ 1.., _)) = self.amounts() else {
            return;
        };
        self.copying = None;
        if selected > MOST {
            self.problem = Some(select::too_much());
            return;
        }
        if let Some(paper) = self.paper() {
            return select::put(context, paper.selected());
        }
        let text = match (self.mode, &mut self.text) {
            (Some(Mode::Bytes), _) => self.bytes.text(context),
            (_, Part::Ready(Reading::Short(text))) => {
                let selected = self.selection.range();
                let part = selected.start as usize..selected.end as usize;
                Text::Here(text.whole()[part].to_owned())
            }
            (_, Part::Ready(Reading::Long(long))) => long.selected_text(context),
            _ => return,
        };
        match text {
            Text::Here(text) => select::put(context, &text),
            Text::Loading(task) => self.copying = Some(task),
        }
    }

    fn show_text(&mut self, ui: &mut Ui, wrap: bool) -> Option<Response> {
        let percent = self.percent();
        let text = match &mut self.text {
            Part::Ready(Reading::Long(long)) => return long.show(ui, wrap),
            Part::Ready(Reading::Short(text)) => text,
            _ => {
                waiting(ui, ui.available_rect_before_wrap(), percent);
                return None;
            }
        };
        if let Some(place) = self.selection.line() {
            let line = text.line_at(place as usize);
            self.selection.set(line.start as u64..line.end as u64);
        }
        let count = text.rows.len();
        let frame = Frame::new(ui, count.to_string().len(), wrap);
        let texts = (0..count).rev().map(|index| text.row(index));
        let last = frame.last_top(texts, count);
        let area = self.text_rows.show(ui, last as u64, frame.look.row);
        let top = self.text_rows.top as usize;
        let near = top..count.min(top + 100);
        let widest = near.map(|index| columns(text.row(index))).max();
        let p = palette(ui);
        let mark = p.accent.gamma_multiply(0.45);
        let found = self.found.as_ref();
        let found_row = found.map(|found| text.row_at(found.start));
        let mut look = self.colors.as_ref().map(Colors::look);
        let rows = (top..count).map(|index| {
            let row = text.row(index);
            let (line_index, offset) = text.place(index);
            let pieces = look.as_mut().map_or(&[][..], |look| look.line(line_index));
            let start = text.range(index).start;
            let found = found
                .map(|found| found.start.saturating_sub(start)..found.end.saturating_sub(start));
            let mut job = LayoutJob::default();
            for (range, kind) in parts(row, offset, pieces) {
                let color = kind.map_or(p.text, |kind| kind.color(p));
                add(
                    &mut job,
                    &frame.look,
                    row,
                    range,
                    found.as_ref(),
                    color,
                    mark,
                );
            }
            Drawn {
                row: Placed {
                    text: row,
                    start: start as u64,
                    next: text.next(index) as u64,
                },
                job,
                number: text.rows[index].number.map(u64::from),
                is_marked: found_row == Some(index),
            }
        });
        let widest = widest.unwrap_or(0);
        let (response, rows) = draw(ui, area, &frame, widest, rows, &mut self.selection);
        if rows != 0 {
            self.text_rows.by(rows);
        }
        Some(response)
    }

    fn show_document(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) -> Option<Response> {
        let percent = self.percent();
        let Some(paper) = self.paper_mut() else {
            waiting(ui, ui.available_rect_before_wrap(), percent);
            return None;
        };
        let (response, address) = paper.show(ui);
        acts.extend(address.map(Act::Browse));
        Some(response)
    }

    fn show_picture(&mut self, ui: &mut Ui) {
        let percent = self.percent();
        let Part::Ready(picture) = &mut self.picture else {
            waiting(ui, ui.available_rect_before_wrap(), percent);
            return;
        };
        let area = ui.available_rect_before_wrap();
        let points = ui.ctx().pixels_per_point();
        let natural = Vec2::from(picture.size) / points;
        let mut fitting = (area.width() / natural.x).min(area.height() / natural.y);
        if let Contents::Pixels(image) = &mut picture.contents {
            fitting = fitting.min(1.0);
            self.shown
                .get_or_insert_with(|| Shown::new(ui.ctx(), std::mem::take(image)));
        }
        let steps = std::mem::take(&mut self.zoom_steps);
        if steps != 0 {
            let zoom = self.zoom.unwrap_or(fitting) * 1.25_f32.powi(steps);
            self.zoom = Some(zoom.clamp(0.02, 32.0));
        }
        if ui.rect_contains_pointer(area) {
            let turned = ui.input(|input| input.smooth_scroll_delta().y);
            if turned != 0.0 {
                let zoom = self.zoom.unwrap_or(fitting) * (turned / 200.0).exp();
                self.zoom = Some(zoom.clamp(0.02, 32.0));
            }
        }
        let shown = natural * self.zoom.unwrap_or(fitting);
        if let Contents::Drawing(drawing) = &picture.contents {
            let longest = (shown.max_elem() * points).round() as u32;
            let longest = longest.clamp(1, DRAWING.min(largest_texture(ui)));
            if self.drawing.is_none() && self.drawn != longest {
                self.drawn = longest;
                let (drawing, urgency) = (drawing.clone(), self.urgency.clone());
                self.drawing = Some(Task::start_with(ui.ctx(), move |wish| {
                    let taken = room_for_drawing(longest, &urgency, &|| wish.is_gone());
                    let _taken = taken.map_err(Problem::from)?;
                    let pixels = drawing.draw(longest, room().limit()).map_err(broken)?;
                    Ok(picture::to_egui(&pixels.into()))
                }));
            }
        }
        let Some(Shown {
            texture,
            is_transparent,
        }) = &self.shown
        else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let source = egui::scroll_area::ScrollSource {
            mouse_wheel: false,
            ..Default::default()
        };
        ScrollArea::both()
            .auto_shrink(false)
            .scroll_source(source)
            .show(ui, |ui| {
                let space = shown.max(ui.available_size());
                let (place, response) = ui.allocate_exact_size(space, Sense::hover());
                let place = Rect::from_center_size(place.center(), shown);
                if *is_transparent {
                    squares(ui, place);
                }
                let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter()
                    .image(texture.id(), place, whole, Color32::WHITE);
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Image, true, format::name(&self.entry))
                });
            });
    }
}
