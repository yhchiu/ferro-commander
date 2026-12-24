//! Which parts of a drawing use others.
//!
//! The library follows them again and again, and would take years for a small file in which
//! every pattern uses another one ten times. So they are counted before.

use resvg::usvg::roxmltree::{Document, Node, NodeId};
use std::collections::{HashMap, hash_map::Entry};

/// How many elements there are if everything that is used is written out as often as it is
/// used. What it does not understand it counts too often rather than not at all.
pub fn count(document: &Document) -> f64 {
    Uses::new(document).count(document.root()).all
}

/// How an element uses another one.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// Is inside of it, or copied into it.
    Content,
    /// For the element as a whole.
    Whole,
    /// For it and everything inside of it.
    Paint,
    /// At every point of all lines.
    Marker,
}

#[derive(Clone, Copy, Default)]
struct Count {
    /// The element and what is inside of it.
    own: f64,
    /// The points of its lines.
    points: f64,
    /// With everything that is used for this.
    all: f64,
}

struct Uses<'a> {
    ids: HashMap<&'a str, Node<'a, 'a>>,
    /// What rules for the style of all elements with a name, a class or an id use.
    rules: HashMap<String, Vec<(String, How)>>,
}

impl<'a> Uses<'a> {
    fn new(document: &'a Document<'a>) -> Self {
        let mut found = Self {
            ids: HashMap::new(),
            rules: HashMap::new(),
        };
        for node in document.descendants() {
            if let Some(id) = node.attribute("id") {
                found.ids.entry(id).or_insert(node);
            }
            if node.tag_name().name() == "style" {
                let texts = node.children().filter_map(|part| part.text());
                found.read_rules(&texts.collect::<String>());
            }
        }
        found
    }

    fn read_rules(&mut self, sheet: &str) {
        let mut parts = sheet.split("/*");
        let mut text = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            text += part.split_once("*/").map_or("", |(_, rest)| rest);
        }
        for rule in text.split('}') {
            let Some((selectors, style)) = rule.rsplit_once('{') else {
                continue;
            };
            let used = of_style(style);
            if used.is_empty() {
                continue;
            }
            for selector in selectors.split(',') {
                let is_between = |sign: char| sign.is_whitespace() || ">+~".contains(sign);
                let last = selector.trim_end().rsplit(is_between).next();
                let last = last.unwrap_or_default();
                // An element must have all of it, so one part is enough. Conditions are taken
                // as fulfilled.
                let is_name = |sign: char| sign.is_alphanumeric() || "-_.#".contains(sign);
                let name = match last.rfind(['.', '#']) {
                    _ if last.is_empty() || !last.chars().all(is_name) => "*",
                    Some(start) => &last[start..],
                    None => last,
                };
                self.rules
                    .entry(name.into())
                    .or_default()
                    .extend(used.clone());
            }
        }
    }

    fn of(&self, node: Node<'a, 'a>) -> Vec<(Node<'a, 'a>, How)> {
        let children = node.children().filter(Node::is_element);
        let mut found: Vec<_> = children.map(|child| (child, How::Content)).collect();
        let mut add = |id: &str, how| {
            if let Some(target) = self.ids.get(id) {
                found.push((*target, how));
            }
        };
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            if name == "href"
                && let Some(id) = value.trim().strip_prefix('#')
            {
                add(id, How::Content);
            }
            let used = match name {
                "style" => of_style(value),
                _ => of_property(name, value),
            };
            for (id, how) in used {
                add(&id, how);
            }
        }
        if !self.rules.is_empty() {
            let classes = node.attribute("class").unwrap_or_default();
            let classes = classes.split_whitespace().map(|name| format!(".{name}"));
            let id = node.attribute("id").map(|id| format!("#{id}"));
            let names = [node.tag_name().name().to_owned(), "*".to_owned()];
            for name in classes.chain(id).chain(names) {
                for (id, how) in self.rules.get(&name).into_iter().flatten() {
                    add(id, *how);
                }
            }
        }
        found
    }

    fn count(&self, root: Node<'a, 'a>) -> Count {
        // Those that are not finished yet count nothing. If they are needed, they use
        // themselves, which the library notices.
        let mut counts = HashMap::new();
        let mut open = vec![(root, None)];
        while let Some((node, uses)) = open.pop() {
            if let Some(uses) = uses {
                let count = add_up(node, uses, &counts);
                counts.insert(node.id(), count);
            } else if let Entry::Vacant(count) = counts.entry(node.id()) {
                count.insert(Count::default());
                let uses = self.of(node);
                let next: Vec<_> = uses.iter().map(|(used, _)| (*used, None)).collect();
                open.push((node, Some(uses)));
                open.extend(next);
            }
        }
        counts.remove(&root.id()).unwrap_or_default()
    }
}

fn add_up(node: Node, uses: Vec<(Node, How)>, counts: &HashMap<NodeId, Count>) -> Count {
    let of = |how| {
        let uses = uses.iter().filter(move |(_, other)| *other == how);
        uses.filter_map(|(used, _)| counts.get(&used.id()))
    };
    let line = node.attribute("d").or(node.attribute("points"));
    let mut count = Count {
        own: 1.0,
        points: line.map_or(0, str::len) as f64 / 2.0,
        all: 1.0,
    };
    for part in of(How::Content) {
        count.own += part.own;
        count.points += part.points;
        count.all += part.all;
    }
    // The shapes of a marker can have the color of the line.
    let markers: f64 = of(How::Marker).map(|marker| marker.own).sum();
    let painted = count.own + markers * count.points;
    count.all += of(How::Whole).map(|used| used.all).sum::<f64>();
    count.all += of(How::Marker).map(|used| used.all).sum::<f64>() * count.points;
    count.all += of(How::Paint).map(|used| used.all).sum::<f64>() * painted;
    count
}

fn of_style(style: &str) -> Vec<(String, How)> {
    let properties = style.split(';').filter_map(|part| part.split_once(':'));
    let used = properties.map(|(name, value)| of_property(name.trim(), value));
    used.flatten().collect()
}

/// Finds `url(#id)`, also with quotation marks.
fn of_property(name: &str, value: &str) -> Vec<(String, How)> {
    let how = match name {
        "fill" | "stroke" => How::Paint,
        _ if name.starts_with("marker") => How::Marker,
        _ => How::Whole,
    };
    let addresses = value.split('(').skip(1);
    let addresses = addresses.filter_map(|rest| rest.split(')').next());
    let is_around = |sign: char| sign.is_whitespace() || matches!(sign, '"' | '\'');
    let ids = addresses.filter_map(|address| address.trim_matches(is_around).strip_prefix('#'));
    ids.map(|id| (id.to_owned(), how)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elements(content: &str) -> f64 {
        let text = format!("<svg>{content}</svg>");
        // The document itself counts as one, and so does the picture.
        count(&Document::parse(&text).unwrap()) - 2.0
    }

    #[test]
    fn what_is_used_counts_as_often_as_it_is_used() {
        let group = "<g id='a'><rect/><rect/></g>";
        assert_eq!(elements(group), 3.0);
        assert_eq!(elements(&format!("{group}<use href='#a'/>")), 3.0 + 4.0);
        assert_eq!(elements("<use href='#none'/>"), 1.0);
        let pattern = "<pattern id='p'><rect/></pattern>";
        for how in [
            "<g fill='url(#p)'><rect/><rect/></g>",
            "<g style='opacity: 1; fill : url( \"#p\" ) red'><rect/><rect/></g>",
        ] {
            let expected = 2.0 + 3.0 + 3.0 * 2.0;
            assert_eq!(elements(&format!("{pattern}{how}")), expected, "{how}");
        }
        let used = "class='x c' id='i'";
        for (selector, is_used) in [
            ("path", true),
            ("b, g > path.c", true),
            ("@media screen { #i", true),
            ("/* } */ path:first-child", true),
            ("g, .d, #x, path.x > b", false),
        ] {
            let style = format!("<style>{selector} {{ stroke: url('#p') }}</style>");
            let expected = 2.0 + 1.0 + if is_used { 3.0 } else { 1.0 };
            let text = format!("{pattern}{style}<path {used}/>");
            // The rule for all elements is also one for those in the pattern, and so on.
            let count = elements(&text);
            let is_right = match selector.contains(':') {
                true => count > expected,
                false => count == expected,
            };
            assert!(is_right, "{selector}: {count}");
        }
        // For the group as a whole, not for everything in it.
        let clip = "<clipPath id='p'><rect/></clipPath>";
        let group = "<g clip-path='url(#p)'><rect/><rect/></g>";
        assert_eq!(elements(&format!("{clip}{group}")), 2.0 + 3.0 + 2.0);
    }

    #[test]
    fn markers_are_at_every_point() {
        let marker = "<marker id='m'><path/></marker>";
        let line = "<path marker-mid='url(#m)' d='M0 0h9v9'/>";
        assert_eq!(elements(&format!("{marker}{line}")), 2.0 + 1.0 + 2.0 * 4.0);
    }

    #[test]
    fn what_uses_itself_has_an_end() {
        let circle = "<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/></g>";
        assert!(elements(circle) < 20.0);
        assert!(elements("<pattern id='p'><rect fill='url(#p)'/></pattern>") < 10.0);
    }
}
