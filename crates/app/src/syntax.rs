//! Finds out what the words of programs and other formal texts are, to give them colours.
//!
//! This happens in the background, line by line. After a change only the lines that may
//! have become something else are looked at again.

use crate::theme::Palette;
use egui::{Color32, Context};
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// More text than this stays without colours after it.
pub const MOST: usize = 2 << 20;
/// Longer lines are usually not made for people, and take very long.
const LONGEST: usize = 4000;
/// The state is remembered whenever this many lines were looked at.
const STEP: usize = 16;

/// It takes a moment to load them, so this should not happen while something is drawn.
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// What a part of a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Comment,
    Keyword,
    Text,
    Number,
    Function,
    Type,
    /// Of a key, an attribute or a tag.
    Name,
    Heading,
    Inserted,
    Deleted,
}

/// Strings can be the keys of something.
static KEY: LazyLock<Scope> = LazyLock::new(|| scope("meta.mapping.key"));

fn scope(name: &str) -> Scope {
    Scope::new(name).expect("a short scope")
}

/// Rules for scopes that begin like this. The first one counts.
static RULES: LazyLock<Vec<(Scope, Option<Kind>)>> = LazyLock::new(|| {
    use Kind::*;
    let rules = [
        ("comment", Some(Comment)),
        ("punctuation.definition.comment", Some(Comment)),
        ("constant.character.escape", Some(Number)),
        ("constant.other.placeholder", Some(Number)),
        ("string", Some(Text)),
        ("punctuation.definition.string", Some(Text)),
        ("constant", Some(Number)),
        ("punctuation.definition.constant", Some(Number)),
        ("punctuation.definition.numeric", Some(Number)),
        ("punctuation.separator.decimal", Some(Number)),
        ("keyword.other.definition", Some(Name)),
        ("keyword", Some(Keyword)),
        ("storage", Some(Keyword)),
        ("variable.language", Some(Keyword)),
        ("variable.annotation", Some(Function)),
        ("variable.function", Some(Function)),
        ("support.function", Some(Function)),
        ("support.macro", Some(Function)),
        ("entity.name.function", Some(Function)),
        ("entity.name.macro", Some(Function)),
        ("entity.name.tag", Some(Name)),
        ("entity.other.attribute-name", Some(Name)),
        ("support.type.property-name", Some(Name)),
        ("markup.heading", Some(Heading)),
        ("punctuation.definition.heading", Some(Heading)),
        ("entity.name.section", Some(Heading)),
        ("entity.section", Some(Heading)),
        ("meta.diff.header", Some(Heading)),
        ("punctuation.definition.from-file", Some(Heading)),
        ("punctuation.definition.to-file", Some(Heading)),
        ("meta.diff.range", Some(Function)),
        ("punctuation.definition.range", Some(Function)),
        ("entity.name", Some(Type)),
        ("entity.other.inherited-class", Some(Type)),
        ("support.type", Some(Type)),
        ("support.class", Some(Type)),
        ("markup.inserted", Some(Inserted)),
        ("markup.deleted", Some(Deleted)),
        ("punctuation.definition.inserted", Some(Inserted)),
        ("punctuation.definition.deleted", Some(Deleted)),
        ("markup.raw", Some(Text)),
        ("markup.underline.link", Some(Function)),
        // Whatever else it is in, these are nothing special.
        ("punctuation", None),
        ("variable", None),
        ("meta.interpolation", None),
        ("source", None),
        ("text", None),
        ("invalid", None),
    ];
    Vec::from(rules.map(|(name, kind)| (scope(name), kind)))
});

impl Kind {
    pub fn color(self, p: &Palette) -> Color32 {
        match self {
            Self::Comment => p.comment,
            Self::Keyword => p.keyword,
            Self::Text => p.string,
            Self::Number => p.number,
            Self::Function => p.function,
            Self::Type => p.class,
            Self::Name => p.name,
            Self::Heading => p.accent_text,
            Self::Inserted => p.success,
            Self::Deleted => p.danger,
        }
    }
}

/// A part of a line that has a colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// Bytes in the line.
    pub range: Range<usize>,
    pub kind: Kind,
}

/// What is known when a line begins.
#[derive(Clone, PartialEq)]
struct Place {
    parser: ParseState,
    scopes: ScopeStack,
}

/// Takes lines one after the other.
struct Reader {
    place: Place,
    /// What the rules say about scopes that were seen.
    rules: HashMap<Scope, Option<Option<Kind>>>,
    line: String,
}

impl Reader {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            place: Place {
                parser: ParseState::new(syntax),
                scopes: ScopeStack::new(),
            },
            rules: HashMap::new(),
            line: String::new(),
        }
    }

    fn read(&mut self, line: &str) -> Vec<Piece> {
        if line.len() > LONGEST {
            return Vec::new();
        }
        self.line.clear();
        self.line.push_str(line.strip_suffix('\r').unwrap_or(line));
        let length = self.line.len();
        self.line.push('\n');
        // Lines that the syntax cannot handle stay as they are.
        let steps = self.place.parser.parse_line(&self.line, &SYNTAXES);
        let steps = steps.unwrap_or_default();
        let mut pieces: Vec<Piece> = Vec::new();
        let mut from = 0;
        let ends = steps.iter().map(|&(at, _)| at.min(length));
        let ends: Vec<_> = ends.chain([length]).collect();
        for (index, to) in ends.into_iter().enumerate() {
            if from < to {
                if let Some(kind) = self.kind(from..to) {
                    match pieces.last_mut() {
                        Some(last) if last.kind == kind && last.range.end == from => {
                            last.range.end = to;
                        }
                        _ => pieces.push(Piece {
                            range: from..to,
                            kind,
                        }),
                    }
                }
                from = to;
            }
            if let Some((_, step)) = steps.get(index) {
                // It only fails if there are more ends than beginnings.
                let _ = self.place.scopes.apply(step);
            }
        }
        pieces
    }

    fn kind(&mut self, range: Range<usize>) -> Option<Kind> {
        let rules = &mut self.rules;
        let mut rule = |scope: &Scope| {
            *rules.entry(*scope).or_insert_with(|| {
                let mut rules = RULES.iter();
                let rule = rules.find(|(start, _)| start.is_prefix_of(*scope));
                rule.map(|(_, kind)| *kind)
            })
        };
        let scopes = &self.place.scopes.scopes;
        let kind = scopes.iter().rev().find_map(&mut rule)??;
        if matches!(kind, Kind::Text | Kind::Number)
            && scopes.iter().any(|scope| KEY.is_prefix_of(*scope))
        {
            return Some(Kind::Name);
        }
        let is_word = |text: &str| text.contains(|c: char| c.is_alphabetic() || c == '#');
        // Operators are easy to tell without a colour.
        (kind != Kind::Keyword || is_word(&self.line[range])).then_some(kind)
    }
}

/// Which syntax a text has.
fn detect(name: &str, text: &str) -> Option<&'static SyntaxReference> {
    let end = name.rsplit_once('.').map(|(_, end)| end);
    let first = text.lines().next().unwrap_or_default();
    let names = [Some(name), end].into_iter().flatten();
    let syntax = names
        .filter_map(|name| SYNTAXES.find_syntax_by_extension(name))
        .next();
    let syntax = syntax.or_else(|| {
        let is_short = first.len() <= LONGEST;
        is_short.then(|| SYNTAXES.find_syntax_by_first_line(first))?
    });
    syntax.filter(|syntax| !is_plain(syntax))
}

/// Whether there is a language whose files have this name or this ending.
pub fn is_known(name: &str) -> bool {
    let syntax = SYNTAXES.find_syntax_by_extension(name);
    syntax.is_some_and(|syntax| !is_plain(syntax))
}

fn is_plain(syntax: &SyntaxReference) -> bool {
    syntax.name == SYNTAXES.find_syntax_plain_text().name
}

/// The lines of a text with their parts that have a colour. There are none if nobody knows
/// the language. The name can be the end of a file name, too.
pub fn read<'a>(language: &str, text: &'a str) -> impl Iterator<Item = (&'a str, Vec<Piece>)> {
    let name = language.to_ascii_lowercase();
    let name = match &*name {
        "shell" | "console" | "zsh" => "sh",
        "csharp" => "cs",
        "golang" => "go",
        name => name,
    };
    let syntax = SYNTAXES.find_syntax_by_token(name);
    let mut reader = syntax.filter(|syntax| !is_plain(syntax)).map(Reader::new);
    let mut lines = text.split('\n');
    std::iter::from_fn(move || {
        let reader = reader.as_mut()?;
        let line = lines.next()?;
        Some((line, reader.read(line)))
    })
}

/// The names of all syntaxes that there are, without the one of plain text.
pub fn names() -> Vec<&'static str> {
    let syntaxes = SYNTAXES.syntaxes().iter();
    let known = syntaxes.filter(|syntax| !syntax.hidden && !is_plain(syntax));
    let mut names: Vec<_> = known.map(|syntax| &*syntax.name).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

struct State {
    /// Of the file.
    name: String,
    /// The syntax, if it is known whether there is one.
    syntax: Option<Option<&'static SyntaxReference>>,
    text: Arc<str>,
    /// Is another one after each change.
    version: u64,
    lines: Vec<Vec<Piece>>,
    /// What is known where some of the lines begin, in their order. It is right up to the
    /// first of `open`. What follows was right before something in front of it changed.
    places: Vec<(usize, Place)>,
    /// Lines that have to be read, with all after them until everything is as it was before.
    open: BTreeSet<usize>,
    /// The lines that were looked at last.
    seen: Range<usize>,
    /// Is another one whenever they may have other colours.
    revision: u64,
    is_gone: bool,
}

struct Shared {
    state: Mutex<State>,
    news: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What is known about the syntax of one text.
pub struct Colors(Arc<Shared>);

/// The part of a text that gets colours.
fn beginning(text: &str) -> &str {
    if text.len() <= MOST {
        return text;
    }
    let end = text.as_bytes()[..MOST].iter().rposition(|&b| b == b'\n');
    &text[..end.unwrap_or(0)]
}

fn count_lines(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count()
}

impl Colors {
    pub fn new(context: &Context, name: &str, text: &str) -> Self {
        let text = beginning(text);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                name: name.to_owned(),
                syntax: None,
                text: text.into(),
                version: 0,
                lines: vec![Vec::new(); count_lines(text) + 1],
                places: Vec::new(),
                open: BTreeSet::from([0]),
                seen: 0..0,
                revision: 0,
                is_gone: false,
            }),
            news: Condvar::new(),
        });
        let (colors, context) = (Self(shared.clone()), context.clone());
        thread::spawn(move || {
            let _end = End(&shared);
            work(&shared, &context);
        });
        colors
    }

    /// The text was changed. Waits a moment, so that the new words have their colours when
    /// they are drawn.
    pub fn set_text(&self, text: &str) {
        const PATIENCE: Duration = Duration::from_millis(6);
        let text = beginning(text);
        let mut state = self.0.state();
        if *state.text == *text {
            return;
        }
        let (old, new) = changed_lines(&state.text, text);
        state.text = text.into();
        state.version += 1;
        state.revision += 1;
        // The old colours are better than none until there are new ones.
        let count = new.len().min(old.len());
        state.lines.splice(
            old.start + count..old.end,
            vec![Vec::new(); new.len() - count],
        );
        let moved = |line: usize| line + new.end - old.end;
        let is_kept = |line: usize| line <= old.start || line >= old.end;
        state.places.retain(|&(line, _)| is_kept(line));
        for (line, _) in &mut state.places {
            if *line >= old.end {
                *line = moved(*line);
            }
        }
        let open = std::mem::take(&mut state.open).into_iter();
        let open = open.filter(|&line| is_kept(line));
        state.open = open
            .map(|line| if line >= old.end { moved(line) } else { line })
            .chain([old.start])
            .collect();
        self.0.news.notify_all();
        let is_unread = |state: &mut State| state.open.first().is_some_and(|&at| at < new.end);
        let news = &self.0.news;
        drop(news.wait_timeout_while(state, PATIENCE, is_unread));
    }

    /// Whether there is still something to find out.
    pub fn is_busy(&self) -> bool {
        !self.0.state().open.is_empty()
    }

    /// The name of the syntax if the text has one.
    pub fn syntax(&self) -> Option<&'static str> {
        Some(&self.0.state().syntax??.name)
    }

    /// Takes the syntax with this name, or none.
    pub fn set_syntax(&self, name: Option<&str>) {
        let mut state = self.0.state();
        state.syntax = Some(name.and_then(|name| SYNTAXES.find_syntax_by_name(name)));
        state.version += 1;
        state.revision += 1;
        state.places.clear();
        state.open = BTreeSet::from([0]);
        state.lines.iter_mut().for_each(Vec::clear);
        self.0.news.notify_all();
    }

    /// Is another number whenever the lines that were looked at last can have other colours.
    pub fn revision(&self) -> u64 {
        self.0.state().revision
    }

    /// For drawing. Nothing new is found out as long as this is there.
    pub fn look(&self) -> Look<'_> {
        let mut state = self.0.state();
        state.seen = 0..0;
        Look(state)
    }
}

impl Drop for Colors {
    fn drop(&mut self) {
        self.0.state().is_gone = true;
        self.0.news.notify_all();
    }
}

pub struct Look<'a>(MutexGuard<'a, State>);

impl Look<'_> {
    /// The parts of a line with a colour, in their order. Their ends can be anywhere in a
    /// line that was just changed.
    pub fn line(&mut self, line: usize) -> &[Piece] {
        let seen = &mut self.0.seen;
        let start = if seen.end == 0 { line } else { seen.start };
        *seen = start.min(line)..seen.end.max(line + 1);
        self.0.lines.get(line).map_or(&[], Vec::as_slice)
    }
}

/// The lines that are not the same in two texts, in the old and in the new one. There is at
/// least one in both.
fn changed_lines(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    /// Large pieces are compared faster.
    const PIECE: usize = 1024;
    let (old, new) = (old.as_bytes(), new.as_bytes());
    let pieces = old.chunks_exact(PIECE).zip(new.chunks_exact(PIECE));
    let same = pieces.take_while(|(a, b)| a == b).count() * PIECE;
    let bytes = old[same..].iter().zip(&new[same..]);
    let start = same + bytes.take_while(|(a, b)| a == b).count();

    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let pieces = old_rest
        .rchunks_exact(PIECE)
        .zip(new_rest.rchunks_exact(PIECE));
    let same = pieces.take_while(|(a, b)| a == b).count() * PIECE;
    let ends = |rest: &'_ [u8]| rest.len() - same;
    let bytes = old_rest[..ends(old_rest)].iter().rev();
    let bytes = bytes.zip(new_rest[..ends(new_rest)].iter().rev());
    let end = same + bytes.take_while(|(a, b)| a == b).count();

    let count = |bytes: &[u8]| bytes.iter().filter(|&&byte| byte == b'\n').count();
    let first = count(&old[..start]);
    let lines = |rest: &[u8]| first..first + count(&rest[..rest.len() - end]) + 1;
    (lines(old_rest), lines(new_rest))
}

/// Nobody waits for a thread that is gone.
struct End<'a>(&'a Shared);

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.state().open.clear();
        self.0.news.notify_all();
    }
}

/// Reads what is open until nobody is interested anymore.
fn work(shared: &Shared, context: &Context) {
    /// Drawing more often takes time that would be missing here.
    const PAUSE: Duration = Duration::from_millis(50);
    let mut told = Instant::now();
    loop {
        let is_idle = |state: &mut State| state.open.is_empty() && !state.is_gone;
        let state = shared.news.wait_while(shared.state(), is_idle);
        let mut state = state.unwrap_or_else(PoisonError::into_inner);
        if state.is_gone {
            return;
        }
        let (version, text) = (state.version, state.text.clone());
        let Some(syntax) = state.syntax else {
            let name = state.name.clone();
            drop(state);
            let syntax = detect(&name, &text);
            shared.state().syntax.get_or_insert(syntax);
            continue;
        };
        let Some(syntax) = syntax else {
            state.open.clear();
            shared.news.notify_all();
            context.request_repaint();
            continue;
        };
        drop(state);
        let lines: Vec<&str> = text.split('\n').collect();
        let mut reader = Reader::new(syntax);
        let start = reader.place.clone();
        while let Some(news) = read_some(shared, version, &lines, &mut reader, &start) {
            if (news.is_seen && told.elapsed() > PAUSE) || news.is_last {
                told = Instant::now();
                context.request_repaint();
            }
        }
    }
}

struct News {
    is_seen: bool,
    is_last: bool,
}

/// Reads a few lines, unless there is nothing left or something else to do.
fn read_some(
    shared: &Shared,
    version: u64,
    lines: &[&str],
    reader: &mut Reader,
    start: &Place,
) -> Option<News> {
    let state = shared.state();
    let is_current = |state: &State| state.version == version && !state.is_gone;
    let open = *state.open.first().filter(|_| is_current(&state))?;
    let next = state.places.partition_point(|&(line, _)| line <= open);
    let place = next.checked_sub(1).map(|index| &state.places[index]);
    let from = place.map_or(0, |(line, _)| *line);
    reader.place = place.map_or(start, |(_, place)| place).clone();
    let end = state
        .places
        .get(next)
        .map_or(lines.len(), |(line, _)| *line);
    let to = end.min(from + STEP);
    drop(state);

    let mut read: Vec<_> = lines[from..to]
        .iter()
        .map(|line| reader.read(line))
        .collect();

    let mut state = shared.state();
    if !is_current(&state) {
        return None;
    }
    state.lines[from..to].swap_with_slice(&mut read);
    state.open = state.open.split_off(&to);
    if to < lines.len() {
        let place = (to, reader.place.clone());
        match state.places.get_mut(next).filter(|(line, _)| *line == to) {
            // All that follows is still right, up to the next open line.
            Some(old) if *old == place => {}
            old => {
                match old {
                    Some(old) => *old = place,
                    None => state.places.insert(next, place),
                }
                state.open.insert(to);
            }
        }
    }
    let is_seen = from < state.seen.end && state.seen.start < to;
    state.revision += u64::from(is_seen);
    shared.news.notify_all();
    Some(News {
        is_seen,
        is_last: state.open.is_empty(),
    })
}
