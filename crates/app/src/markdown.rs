//! Reads Markdown.
//!
//! What comes out is what people can read, in small blocks that can be drawn one by one.
//! There are no tags in it, and nothing in it does anything by itself. In particular,
//! pictures are only described, because loading one from the network would tell others
//! that the file was opened.

use crate::{
    content::width,
    syntax::{self, Kind as Color},
};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag,
    TagEnd,
};
use std::{collections::HashMap, ops::Range};

/// Larger files are only shown as text.
pub const MOST: u64 = 2 << 20;
/// More text than this is not drawn at once.
const LONGEST: usize = 4000;
/// Lines of code that are drawn at once.
const LINES: usize = 40;
/// What is inside of more quotes and lists is not moved further to the right.
const DEEPEST: usize = 12;

/// Whether a file is shown as an article at first.
pub fn is_markdown(name: &str) -> bool {
    let end = name.rsplit_once('.').map(|(_, end)| end);
    end.is_some_and(|end| {
        ["md", "markdown"]
            .iter()
            .any(|known| end.eq_ignore_ascii_case(known))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    pub is_strong: bool,
    pub is_emphasized: bool,
    pub is_struck: bool,
    pub is_code: bool,
    /// The description of a picture.
    pub is_picture: bool,
    /// The index of the address in [`Article::links`].
    pub link: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Bytes of the text of the article.
    pub range: Range<usize>,
    pub style: Style,
}

/// A piece of text with a place of its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    pub range: Range<usize>,
    pub spans: Vec<Span>,
}

/// What a block is inside of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inside {
    Quote,
    List,
}

/// What is in front of the first block of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    Dot,
    /// Also the name of a footnote.
    Number(String),
    Task(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// With a level from 1 to 6.
    Heading(u8),
    Code,
    /// A row of the table with this index.
    Row {
        table: usize,
        is_head: bool,
    },
    /// Without any text.
    Line,
}

/// How far a block is from the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// It is the same thing, but too long to be drawn at once.
    None,
    Small,
    Usual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub gap: Gap,
    /// From the outside to the inside.
    pub inside: Vec<Inside>,
    pub mark: Option<Mark>,
    pub cells: Vec<Cell>,
    /// Where its text begins, with its mark. It ends where the next one begins.
    pub start: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    /// The longest cell of each column.
    pub longest: Vec<Range<usize>>,
    /// 0 is the left side, 1 the middle and 2 the right side.
    pub sides: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Article {
    /// Everything that can be read, and also be copied.
    pub text: String,
    pub blocks: Vec<Block>,
    pub tables: Vec<Table>,
    /// Addresses. They can be anything.
    pub links: Vec<String>,
    /// The blocks where headings and footnotes are.
    anchors: HashMap<String, usize>,
    /// Text in a formal language, with its name.
    code: Vec<(Range<usize>, String)>,
}

/// What happens when the user clicks a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An address that a browser or a program for mail can open.
    Outside(String),
    /// The index of a block.
    Block(usize),
    /// Nothing can be done with it here.
    Nothing,
}

impl Article {
    pub fn read(source: &str) -> Self {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | Options::ENABLE_GFM;
        let mut builder = Builder::default();
        for event in Parser::new_ext(source, options) {
            builder.take(event);
        }
        builder.close();
        builder.article
    }

    /// The block with a certain byte of the text.
    pub fn block_at(&self, byte: usize) -> usize {
        let next = self.blocks.partition_point(|block| block.start <= byte);
        next.saturating_sub(1)
    }

    pub fn target(&self, link: u32) -> Target {
        let address = &*self.links[link as usize];
        if let Some(name) = address.strip_prefix('#') {
            let block = self.anchors.get(&decoded(name));
            return block.map_or(Target::Nothing, |block| Target::Block(*block));
        }
        let kind = address.split_once(':').map(|(kind, _)| kind);
        let is_known = kind.is_some_and(|kind| {
            ["http", "https", "mailto"]
                .iter()
                .any(|known| kind.eq_ignore_ascii_case(known))
        });
        // Nobody writes such characters into an address, except to hide something.
        let is_plain = !address.contains(|c: char| c.is_control() || c.is_whitespace());
        match is_known && is_plain {
            true => Target::Outside(address.to_owned()),
            false => Target::Nothing,
        }
    }

    /// The parts of the text that have a colour because they are code, in their order. It
    /// can take a while to find them.
    pub fn colors(&self, stop: &dyn Fn() -> bool) -> Vec<(Range<usize>, Color)> {
        let mut colors = Vec::new();
        for (range, language) in &self.code {
            let mut start = range.start;
            for (line, pieces) in syntax::read(language, &self.text[range.clone()]) {
                for piece in pieces {
                    let part = start + piece.range.start..start + piece.range.end;
                    colors.push((part, piece.kind));
                }
                start += line.len() + 1;
                if stop() {
                    return colors;
                }
            }
        }
        colors
    }
}

/// Writes `%E4%B8%AD` as what it means.
fn decoded(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let digit = |at: usize| char::from(*bytes.get(at)?).to_digit(16);
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (digit(at + 1), digit(at + 2))
        {
            result.push((high * 16 + low) as u8);
            at += 3;
        } else {
            result.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&result).into_owned()
}

/// What others write to go to a heading.
fn anchor_of(heading: &str) -> String {
    let small = heading.trim().chars().flat_map(char::to_lowercase);
    let kept = small.filter_map(|c| match c {
        ' ' => Some('-'),
        '-' | '_' => Some(c),
        _ => c.is_alphanumeric().then_some(c),
    });
    kept.collect()
}

/// Whether a character belongs to a script without spaces between words.
pub fn is_dense(character: char) -> bool {
    character >= '\u{2e80}'
}

/// The text of a page between its tags. Programs and styles are not text.
fn without_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        let tag = &rest[at..];
        if let Some(comment) = tag.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let inside = &tag[1..];
        if !inside.starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c)) {
            text.push('<');
            rest = inside;
            continue;
        }
        let end = inside.find('>').unwrap_or(inside.len());
        let name = inside[..end].split(|c: char| c.is_whitespace() || c == '/');
        let name = name
            .map(str::to_ascii_lowercase)
            .find(|name| !name.is_empty());
        rest = inside.get(end + 1..).unwrap_or("");
        match name.as_deref() {
            Some(name @ ("script" | "style")) if !inside.starts_with('/') => {
                let mut ends = rest.match_indices("</").map(|(at, _)| at);
                let is_end = |at: &usize| {
                    let found = rest.as_bytes()[at + 2..].get(..name.len());
                    found.is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes()))
                };
                rest = ends.find(is_end).map_or("", |at| &rest[at..]);
            }
            Some(
                "br" | "p" | "div" | "li" | "tr" | "summary" | "h1" | "h2" | "h3" | "h4" | "h5"
                | "h6",
            ) => text.push_str("\n\n"),
            _ => {}
        }
    }
    text.push_str(rest);
    for (name, character) in [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        text = text.replace(name, character);
    }
    text
}

/// Where addresses are that nobody marked as links.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("http") {
        let start = from + at;
        let rest = &text[start..];
        from = start + 4;
        let Some(name) = ["https://", "http://"]
            .iter()
            .find_map(|kind| rest.strip_prefix(kind))
        else {
            continue;
        };
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let is_end = |c: char| c.is_whitespace() || c.is_control() || "<>\"`".contains(c);
        let end = name.find(|c| is_end(c) || is_dense(c));
        let mut address = &rest[..rest.len() - name.len() + end.unwrap_or(name.len())];
        loop {
            let shorter = address.trim_end_matches(['.', ',', ':', ';', '!', '?', '*', '\'']);
            let count = |bracket: char| shorter.matches(bracket).count();
            // One that was opened in the address belongs to it.
            address = match shorter.strip_suffix(')') {
                Some(inside) if count(')') > count('(') => inside,
                _ if shorter.len() == address.len() => break,
                _ => shorter,
            };
        }
        if !address.ends_with('/') || address.len() > "https://".len() {
            found.push(start..start + address.len());
            from = start + address.len();
        }
    }
    found
}

#[derive(Default)]
struct Builder {
    article: Article,
    inside: Vec<Inside>,
    /// Quotes and lists that are not in `inside` because there are too many.
    hidden: usize,
    /// The numbers of the next items.
    lists: Vec<Option<u64>>,
    /// For the next block.
    mark: Option<Mark>,
    is_open: bool,
    strong: u32,
    emphasized: u32,
    struck: u32,
    link: Option<u32>,
    /// The address of the picture whose description is read.
    picture: Option<String>,
    /// A line of the file ended, which is a space between words.
    is_broken: bool,
    /// Text that is read as a whole first, and its language.
    code: Option<(String, String)>,
    html: Option<String>,
    is_first_cell: bool,
    /// How often there was a heading with this name.
    names: HashMap<String, usize>,
    /// The name of the next block.
    name: Option<String>,
}

impl Builder {
    /// Begins a block. The marks of items become a part of the text.
    fn begin(&mut self, kind: Kind, gap: Gap) {
        self.close();
        let text = &mut self.article.text;
        let is_first = self.article.blocks.is_empty();
        match gap {
            _ if is_first => {}
            Gap::None => {}
            Gap::Small => text.push('\n'),
            Gap::Usual => text.push_str("\n\n"),
        }
        let start = text.len();
        let mark = self.mark.take();
        if gap != Gap::None {
            let depth = self.lists.len().min(DEEPEST);
            let level = if mark.is_some() {
                depth.max(1) - 1
            } else {
                depth
            };
            text.push_str(&"  ".repeat(level));
        }
        match &mark {
            Some(Mark::Dot) => text.push_str("• "),
            Some(Mark::Number(number)) => {
                text.push_str(number);
                text.push(' ');
            }
            Some(Mark::Task(true)) => text.push_str("[x] "),
            Some(Mark::Task(false)) => text.push_str("[ ] "),
            None => {}
        }
        let at = text.len();
        self.article.blocks.push(Block {
            kind,
            gap,
            inside: self.inside.clone(),
            mark,
            cells: vec![Cell {
                range: at..at,
                spans: Vec::new(),
            }],
            start,
        });
        self.is_open = true;
        self.is_broken = false;
        if let Some(name) = self.name.take() {
            self.remember(name, self.article.blocks.len() - 1);
        }
    }

    /// Ends a block.
    fn close(&mut self) {
        if !std::mem::take(&mut self.is_open) {
            return;
        }
        let article = &mut self.article;
        let Some(block) = article.blocks.last_mut() else {
            return;
        };
        for cell in &mut block.cells {
            let mut spans = Vec::new();
            for span in cell.spans.drain(..) {
                let style = span.style;
                let is_plain = style.link.is_none() && !style.is_code && !style.is_picture;
                let mut from = span.range.start;
                let text = &article.text[span.range.clone()];
                let found = if is_plain {
                    addresses(text)
                } else {
                    Vec::new()
                };
                for address in found {
                    let start = span.range.start + address.start;
                    let end = span.range.start + address.end;
                    let link = Some(article.links.len() as u32);
                    article.links.push(text[address].to_owned());
                    if from < start {
                        let range = from..start;
                        spans.push(Span { range, style });
                    }
                    spans.push(Span {
                        range: start..end,
                        style: Style { link, ..style },
                    });
                    from = end;
                }
                if from < span.range.end {
                    let range = from..span.range.end;
                    spans.push(Span { range, style });
                }
            }
            cell.spans = spans;
        }
        if let Kind::Row { table, .. } = block.kind {
            let length = |range: &Range<usize>| width(&article.text[range.clone()]);
            let longest = &mut article.tables[table].longest;
            for (longest, cell) in longest.iter_mut().zip(&block.cells) {
                if length(&cell.range) > length(longest) {
                    *longest = cell.range.clone();
                }
            }
        }
    }

    /// Text in an item whose blocks are close to each other has no paragraph of its own.
    fn begin_if_needed(&mut self) {
        if self.is_open {
            return;
        }
        let is_first_of_all = self.lists.len() <= 1
            && self.mark.is_some()
            && !matches!(self.article.blocks.last(), Some(last) if last.inside.last() == Some(&Inside::List));
        let gap = match self.lists.is_empty() || is_first_of_all {
            true => Gap::Usual,
            false => Gap::Small,
        };
        self.begin(Kind::Text, gap);
    }

    fn push(&mut self, text: &str) {
        self.begin_if_needed();
        let is_broken = std::mem::take(&mut self.is_broken);
        let before = self.article.text.chars().next_back();
        let is_between = |c: Option<char>| c.is_some_and(is_dense);
        if is_broken && !(is_between(before) && is_between(text.chars().next())) {
            self.add(" ");
        }
        let mut rest = text;
        loop {
            let block = self.article.blocks.last();
            let is_text = block.is_some_and(|block| !matches!(block.kind, Kind::Row { .. }));
            let used = block.map_or(0, |block| self.article.text.len() - block.start);
            let room = LONGEST.saturating_sub(used);
            if !is_text || rest.len() <= room {
                return self.add(rest);
            }
            let mut end = rest.floor_char_boundary(room);
            if let Some(space) = rest[..end].rfind(' ') {
                end = space + 1;
            }
            let (now, later) = rest.split_at(end);
            self.add(now);
            self.go_on();
            rest = later;
        }
    }

    /// Begins another block for the rest of this one.
    fn go_on(&mut self) {
        if let Some(block) = self.article.blocks.last() {
            self.begin(block.kind, Gap::None);
        }
    }

    fn add(&mut self, text: &str) {
        let start = self.article.text.len();
        self.article.text.push_str(text);
        let range = start..self.article.text.len();
        let style = Style {
            is_strong: self.strong > 0,
            is_emphasized: self.emphasized > 0,
            is_struck: self.struck > 0,
            is_code: false,
            is_picture: self.picture.is_some(),
            link: self.link,
        };
        self.add_span(range, style);
    }

    fn add_span(&mut self, range: Range<usize>, style: Style) {
        let block = self.article.blocks.last_mut();
        let Some(cell) = block.and_then(|block| block.cells.last_mut()) else {
            return;
        };
        cell.range.end = range.end;
        match cell.spans.last_mut() {
            Some(last) if last.style == style && last.range.end == range.start => {
                last.range.end = range.end;
            }
            _ if range.is_empty() => {}
            _ => cell.spans.push(Span { range, style }),
        }
    }

    fn enter(&mut self, inside: Inside) {
        match self.inside.len() < DEEPEST {
            true => self.inside.push(inside),
            false => self.hidden += 1,
        }
    }

    fn leave(&mut self) {
        match self.hidden {
            0 => _ = self.inside.pop(),
            _ => self.hidden -= 1,
        }
    }

    /// Adds code in blocks of some lines.
    fn add_code(&mut self, language: &str, code: &str) {
        let code = code.strip_suffix('\n').unwrap_or(code);
        let mut gap = Gap::Usual;
        let mut start = None;
        let mut rest = code;
        loop {
            self.begin(Kind::Code, gap);
            let from = self.article.text.len();
            start.get_or_insert(from);
            gap = Gap::None;
            let near = &rest[..rest.floor_char_boundary(LONGEST)];
            let mut ends = near.match_indices('\n').map(|(at, _)| at + 1);
            let end = match ends.clone().nth(LINES - 1) {
                Some(end) => end,
                None if near.len() == rest.len() => rest.len(),
                None => ends.next_back().unwrap_or(near.len()),
            };
            let (now, later) = rest.split_at(end);
            self.add(now);
            if later.is_empty() {
                break;
            }
            // The end of the line is not drawn, because the next block begins there.
            if now.ends_with('\n')
                && let Some(cell) = self.article.blocks.last_mut().map(|b| &mut b.cells[0])
            {
                cell.range.end -= 1;
                if let Some(span) = cell.spans.last_mut() {
                    span.range.end -= 1;
                }
            }
            rest = later;
        }
        self.close();
        if !language.is_empty() {
            let range = start.unwrap_or(0)..self.article.text.len();
            self.article.code.push((range, language.to_owned()));
        }
    }

    /// Lets links go to a block. Only the first of those with the same name has it, the
    /// others get numbers.
    fn remember(&mut self, name: String, block: usize) {
        let count = self.names.entry(name.clone()).or_default();
        let unique = match *count {
            0 => name,
            count => format!("{name}-{count}"),
        };
        *count += 1;
        self.article.anchors.entry(unique).or_insert(block);
    }

    fn take(&mut self, event: Event) {
        if let Some((_, code)) = &mut self.code {
            match event {
                Event::Text(text) => code.push_str(&text),
                Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => {
                    let (language, code) = self.code.take().unwrap_or_default();
                    self.add_code(&language, &code);
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.stop(tag),
            Event::Text(text) => self.push(&text),
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.begin_if_needed();
                if std::mem::take(&mut self.is_broken) {
                    self.add(" ");
                }
                let start = self.article.text.len();
                self.article.text.push_str(&text);
                let style = Style {
                    is_code: true,
                    is_strong: self.strong > 0,
                    link: self.link,
                    ..Style::default()
                };
                self.add_span(start..start + text.len(), style);
            }
            Event::Html(html) => match &mut self.html {
                Some(all) => all.push_str(&html),
                None => self.html = Some(html.into_string()),
            },
            Event::InlineHtml(tag) => {
                let name = tag.trim_start_matches('<').to_ascii_lowercase();
                if name.starts_with("br") {
                    self.push("\n");
                }
            }
            Event::FootnoteReference(name) => {
                let link = self.article.links.len() as u32;
                self.article.links.push(format!("#^{name}"));
                let outer = self.link.replace(link);
                self.push(&format!("[{name}]"));
                self.link = outer;
            }
            Event::SoftBreak => self.is_broken = self.is_open,
            Event::HardBreak => self.push("\n"),
            Event::Rule => {
                self.begin(Kind::Line, Gap::Usual);
                self.close();
            }
            Event::TaskListMarker(is_done) => self.mark = Some(Mark::Task(is_done)),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.begin(Kind::Text, Gap::Usual),
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.begin(Kind::Heading(level), Gap::Usual);
            }
            Tag::BlockQuote(kind) => {
                self.close();
                self.enter(Inside::Quote);
                let title = match kind {
                    Some(BlockQuoteKind::Note) => "Note",
                    Some(BlockQuoteKind::Tip) => "Tip",
                    Some(BlockQuoteKind::Important) => "Important",
                    Some(BlockQuoteKind::Warning) => "Warning",
                    Some(BlockQuoteKind::Caution) => "Caution",
                    None => return,
                };
                self.begin(Kind::Text, Gap::Usual);
                self.strong += 1;
                self.push(title);
                self.strong -= 1;
                self.close();
            }
            Tag::CodeBlock(kind) => {
                let info = match &kind {
                    CodeBlockKind::Fenced(info) => &**info,
                    CodeBlockKind::Indented => "",
                };
                let is_end = |c: char| c.is_whitespace() || ",{:".contains(c);
                let language = info.split(is_end).next().unwrap_or_default();
                self.code = Some((language.to_owned(), String::new()));
            }
            Tag::MetadataBlock(_) => self.code = Some(("yaml".to_owned(), String::new())),
            Tag::HtmlBlock => {
                self.close();
                self.html = Some(String::new());
            }
            Tag::List(first) => {
                self.close();
                self.lists.push(first);
                self.enter(Inside::List);
            }
            Tag::Item => {
                self.close();
                self.mark = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let mark = Mark::Number(format!("{number}."));
                        *number = number.saturating_add(1);
                        mark
                    }
                    _ => Mark::Dot,
                });
            }
            Tag::FootnoteDefinition(name) => {
                self.close();
                self.enter(Inside::List);
                self.mark = Some(Mark::Number(format!("{name}.")));
                self.name = Some(format!("^{name}"));
            }
            Tag::Table(sides) => {
                self.close();
                let sides = sides.iter().map(|side| match side {
                    Alignment::None | Alignment::Left => 0,
                    Alignment::Center => 1,
                    Alignment::Right => 2,
                });
                let sides: Vec<_> = sides.collect();
                self.article.tables.push(Table {
                    longest: vec![0..0; sides.len()],
                    sides,
                });
            }
            Tag::TableHead | Tag::TableRow => {
                let is_head = tag == Tag::TableHead;
                let kind = Kind::Row {
                    table: self.article.tables.len().saturating_sub(1),
                    is_head,
                };
                let gap = if is_head { Gap::Usual } else { Gap::Small };
                self.begin(kind, gap);
                self.is_first_cell = true;
            }
            Tag::TableCell => {
                if !std::mem::take(&mut self.is_first_cell) {
                    self.article.text.push('\t');
                    let at = self.article.text.len();
                    if let Some(block) = self.article.blocks.last_mut() {
                        block.cells.push(Cell {
                            range: at..at,
                            spans: Vec::new(),
                        });
                    }
                }
                self.is_broken = false;
            }
            Tag::Emphasis => self.emphasized += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                let kind = if link_type == LinkType::Email {
                    "mailto:"
                } else {
                    ""
                };
                self.link = Some(self.article.links.len() as u32);
                self.article.links.push(format!("{kind}{dest_url}"));
            }
            Tag::Image { dest_url, .. } => self.picture = Some(dest_url.into_string()),
            Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition => {}
        }
    }

    fn stop(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::TableHead | TagEnd::TableRow => self.close(),
            TagEnd::Heading(_) => {
                self.close();
                if let Some(block) = self.article.blocks.last() {
                    let name = anchor_of(&self.article.text[block.start..]);
                    self.remember(name, self.article.blocks.len() - 1);
                }
            }
            TagEnd::BlockQuote(_) => {
                self.close();
                self.leave();
            }
            TagEnd::FootnoteDefinition => {
                self.close();
                self.leave();
            }
            TagEnd::List(_) => {
                self.close();
                self.lists.pop();
                self.leave();
                self.mark = None;
            }
            TagEnd::Item => {
                if self.mark.is_some() {
                    // It is empty, but its number is there.
                    self.begin_if_needed();
                }
                self.close();
            }
            TagEnd::HtmlBlock => {
                let text = without_tags(&self.html.take().unwrap_or_default());
                for part in text.split("\n\n") {
                    let words: Vec<_> = part.split_whitespace().collect();
                    if !words.is_empty() {
                        self.begin(Kind::Text, Gap::Usual);
                        self.push(&words.join(" "));
                        self.close();
                    }
                }
            }
            TagEnd::Emphasis => self.emphasized -= 1,
            TagEnd::Strong => self.strong -= 1,
            TagEnd::Strikethrough => self.struck -= 1,
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                let address = self.picture.take().unwrap_or_default();
                let has_text = self.article.blocks.last().is_some_and(|block| {
                    let spans = block.cells.last().and_then(|cell| cell.spans.last());
                    self.is_open && spans.is_some_and(|span| span.style.is_picture)
                });
                if !has_text {
                    let is_inside = address.starts_with("data:");
                    let name = address.rsplit(['/', '\\']).next().unwrap_or_default();
                    let name = if is_inside || name.is_empty() {
                        "…"
                    } else {
                        name
                    };
                    let name = name.to_owned();
                    self.picture = Some(address);
                    self.push(&name);
                    self.picture = None;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each block with its kind, what it is inside of, and its cells with their styles.
    fn show(source: &str) -> Vec<String> {
        let article = Article::read(source);
        // Places have to be in order, and never in the middle of a character.
        let mut last = 0;
        for block in &article.blocks {
            assert!(block.start >= last);
            last = block.start;
            for cell in &block.cells {
                assert!(cell.range.start >= last);
                assert!(article.text.get(cell.range.clone()).is_some());
                let mut at = cell.range.start;
                for span in &cell.spans {
                    assert_eq!(span.range.start, at, "nothing is missing");
                    at = span.range.end;
                }
                assert_eq!(at, cell.range.end);
                last = at;
            }
        }
        let blocks = article.blocks.iter().map(|block| {
            let mut line = String::new();
            for inside in &block.inside {
                line += if *inside == Inside::Quote { "> " } else { "- " };
            }
            line += &match block.kind {
                Kind::Text => String::new(),
                Kind::Heading(level) => format!("h{level} "),
                Kind::Code => "code ".to_owned(),
                Kind::Row { is_head: true, .. } => "head ".to_owned(),
                Kind::Row { .. } => "row ".to_owned(),
                Kind::Line => "line".to_owned(),
            };
            line += &match &block.mark {
                None => String::new(),
                Some(Mark::Dot) => "• ".to_owned(),
                Some(Mark::Number(number)) => format!("{number} "),
                Some(Mark::Task(is_done)) => format!("{is_done} "),
            };
            let cells = block.cells.iter().map(|cell| {
                let spans = cell.spans.iter().map(|span| {
                    let mut text = article.text[span.range.clone()].to_owned();
                    let style = span.style;
                    for (is_on, mark) in [
                        (style.is_strong, "**"),
                        (style.is_emphasized, "_"),
                        (style.is_struck, "~"),
                        (style.is_code, "`"),
                        (style.is_picture, "!"),
                    ] {
                        if is_on {
                            text = format!("{mark}{text}{mark}");
                        }
                    }
                    match style.link {
                        Some(link) => format!("[{text}]({})", article.links[link as usize]),
                        None => text,
                    }
                });
                spans.collect::<String>()
            });
            line + &cells.collect::<Vec<_>>().join(" | ")
        });
        blocks.collect()
    }

    fn text(source: &str) -> String {
        Article::read(source).text
    }

    #[test]
    fn paragraphs_have_styles() {
        let source = "# One *two*\n\nplain **strong _both_** ~~old~~ `a *b*`\nnext line  \nlast\n\nSub\n---\n\n---\n### Three";
        let blocks = [
            "h1 One _two_",
            "plain **strong **_**both**_ ~old~ `a *b*` next line\nlast",
            "h2 Sub",
            "line",
            "h3 Three",
        ];
        assert_eq!(show(source), blocks);
        let read = "One two\n\nplain strong both old a *b* next line\nlast\n\nSub\n\n\n\nThree";
        assert_eq!(text(source), read);
        // There are no spaces between the words of such scripts.
        assert_eq!(show("中文\n文字 a\nb"), ["中文文字 a b"]);
        assert!(show("").is_empty());
        assert_eq!(text("&amp; &copy; \\*a\\*"), "& © *a*");
    }

    #[test]
    fn lists_and_quotes_are_inside_of_each_other() {
        let source = "- a\n- b\n  1. c\n  2. d\n\n     more\n- [x] done\n- [ ] open\n\n> quote\n> - in it\n>\n> > deep\n";
        let blocks = [
            "- • a",
            "- • b",
            "- - 1. c",
            "- - 2. d",
            "- - more",
            "- true done",
            "- false open",
            "> quote",
            "> - • in it",
            "> > deep",
        ];
        assert_eq!(show(source), blocks);
        let source = "- a\n- b\n  1. c\n  2. d\n- [x] e\n\ntext";
        let read = "• a\n• b\n  1. c\n  2. d\n[x] e\n\ntext";
        assert_eq!(text(source), read);
        assert_eq!(show("5. a\n6. b"), ["- 5. a", "- 6. b"]);
        assert_eq!(show("- \n- a"), ["- • ", "- • a"], "an empty item");
        assert_eq!(show("> [!WARNING]\n> hot"), ["> **Warning**", "> hot"]);
    }

    #[test]
    fn code_is_cut_into_parts_and_gets_colours() {
        let source = "```rust,ignore\nfn main() {}\n\n// end\n```\n\n    indented\n";
        assert_eq!(
            show(source)[0],
            "code `fn main() {}\n\n// end`".replace('`', "")
        );
        assert_eq!(show(source)[1], "code indented");
        let article = Article::read(source);
        let colors = article.colors(&|| false);
        let named = |part: &str, kind| {
            colors
                .iter()
                .any(|(range, color)| &article.text[range.clone()] == part && *color == kind)
        };
        assert!(named("fn", Color::Keyword) && named("main", Color::Function));
        assert!(named("// end", Color::Comment), "{colors:?}");
        assert!(article.colors(&|| true).len() < colors.len());

        let lines: Vec<_> = (0..95).map(|number| format!("line {number}")).collect();
        let source = format!("```\n{}\n```\nafter", lines.join("\n"));
        let article = Article::read(&source);
        assert_eq!(article.text, lines.join("\n") + "\n\nafter");
        let gaps: Vec<_> = article.blocks.iter().map(|block| block.gap).collect();
        assert_eq!(gaps, [Gap::Usual, Gap::None, Gap::None, Gap::Usual]);
        assert!(show(&source)[1].starts_with("code line 40\n"));
        assert!(show(&source)[1].ends_with("\nline 79"));
        assert_eq!(show("---\ntitle: a\n---\nb"), ["code title: a", "b"]);
    }

    #[test]
    fn tables_know_how_wide_they_are() {
        let source = "| a | long title |\n|--|--:|\n| **b** | |\n| 中文 | `x` | more |\n";
        let blocks = ["head a | long title", "row **b** | ", "row 中文 | `x`"];
        assert_eq!(show(source), blocks);
        let article = Article::read(source);
        assert_eq!(article.text, "a\tlong title\nb\t\n中文\tx");
        let [table] = &article.tables[..] else {
            panic!("{:?}", article.tables);
        };
        let longest = table.longest.iter().map(|cell| &article.text[cell.clone()]);
        assert_eq!(longest.collect::<Vec<_>>(), ["中文", "long title"]);
        assert_eq!(table.sides, [0, 2]);
    }

    #[test]
    fn links_lead_only_to_the_web_mail_and_headings() {
        let source = "# The *first* part!\n# 中文 a\n# The first part\n\
            [a](https://a.example/x_(y)) <mail@a.example> [b](#the-first-part-1) [c](#%E4%B8%AD%E6%96%87-a)\n\
            [d](file:///etc/passwd) [e](javascript:alert) [f](other.md) [g](#none) [h](HTTP://b.example)\n\
            [i](<https://a.example/ b>) [j](\\\\server\\share) [k](//c.example)";
        let article = Article::read(source);
        let targets: Vec<_> = (0..article.links.len() as u32)
            .map(|link| article.target(link))
            .collect();
        let outside = |address: &str| Target::Outside(address.to_owned());
        let expected = [
            outside("https://a.example/x_(y)"),
            outside("mailto:mail@a.example"),
            Target::Block(2),
            Target::Block(1),
            Target::Nothing,
            Target::Nothing,
            Target::Nothing,
            Target::Nothing,
            outside("HTTP://b.example"),
            Target::Nothing,
            Target::Nothing,
            Target::Nothing,
        ];
        assert_eq!(targets, expected, "{:?}", article.links);
    }

    #[test]
    fn plain_addresses_are_links() {
        let show = |text: &str| {
            let found = addresses(text).into_iter().map(|range| &text[range]);
            found.map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(
            show("see https://a.example/b_c?d=1&e, or"),
            ["https://a.example/b_c?d=1&e"]
        );
        assert_eq!(
            show("(http://a.example/x) http://b.example."),
            ["http://a.example/x", "http://b.example"]
        );
        assert_eq!(show("https://a.example/x_(y)"), ["https://a.example/x_(y)"]);
        assert_eq!(show("在https://a.example/中文"), ["https://a.example/"]);
        assert!(show("http https:// xhttp://a.example").is_empty());
        let shown = super::tests::show("**https://a.example** `https://b.example`");
        assert_eq!(
            shown,
            ["[**https://a.example**](https://a.example) `https://b.example`"]
        );
    }

    #[test]
    fn pictures_and_tags_are_only_text() {
        let source = "![a logo](https://a.example/logo.png) ![](x/y.png) [![CI](https://b.example)](https://c.example) ![](data:image/png;base64,AA)";
        let shown = "!a logo! !y.png! [!CI!](https://c.example) !…!";
        assert_eq!(show(source), [shown]);
        let source = "<div align=\"center\">\n<!-- no\n comment -->\n<h1>Title &amp; more</h1>\n<script>bad() < 3;</script>\n<img src=x>5 < 6\n</div>\n\nH<sub>2</sub>O<br>next <kbd>Ctrl</kbd>";
        assert_eq!(show(source), ["Title & more", "5 < 6", "H2O\nnext Ctrl"]);
        assert_eq!(without_tags("a <b"), "a ");
        assert_eq!(without_tags("<style>x</style >y<script>z"), "y");
    }

    #[test]
    fn footnotes_lead_to_their_text() {
        let article = Article::read("a[^1] b\n\n[^1]: the *note*\n");
        let shown = show("a[^1] b\n\n[^1]: the *note*\n");
        assert_eq!(shown, ["a[[1]](#^1) b", "- 1. the _note_"]);
        assert_eq!(article.target(0), Target::Block(1));
    }

    #[test]
    fn strange_files_do_no_harm() {
        let start = std::time::Instant::now();
        let cases = [
            ">".repeat(100_000) + " a",
            "- ".repeat(50_000) + "a",
            "[".repeat(100_000),
            "*a ".repeat(100_000),
            "# same\n".repeat(100_000),
            "<script></script>\n".repeat(50_000),
            "![".repeat(50_000) + "](a)",
            "|".repeat(50_000) + "\n" + &"|-".repeat(25_000),
            "`".repeat(100_001),
            "http://".repeat(50_000),
            "\0\u{feff}\r\r\n\u{202e}".repeat(1000),
        ];
        for source in &cases {
            let article = Article::read(source);
            assert!(
                article
                    .blocks
                    .iter()
                    .all(|block| block.inside.len() <= DEEPEST)
            );
        }
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());

        // What is too long to be drawn at once is cut between words.
        let long = "中文 words ".repeat(10_000);
        let article = Article::read(&long);
        assert_eq!(article.text, long.trim_end());
        assert!(article.blocks.len() > 30);
        for block in &article.blocks {
            let range = block.cells[0].range.clone();
            assert!(range.len() <= LONGEST);
            assert!(!article.text[range].starts_with(' '));
        }
        assert_eq!(article.block_at(0), 0);
        assert_eq!(
            article.block_at(article.text.len()),
            article.blocks.len() - 1
        );
    }

    #[test]
    fn names_tell_what_is_markdown() {
        assert!(is_markdown("README.md") && is_markdown("a.b.Markdown"));
        assert!(!is_markdown("md") && !is_markdown("a.md.txt") && !is_markdown("a"));
    }
}
