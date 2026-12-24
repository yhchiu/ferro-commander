//! Colours for programs and other formal texts.

use eframe::egui::Context;
use ferro_app::syntax::{Colors, Kind, MOST, names};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn colors(name: &str, text: &str) -> Colors {
    wait(Colors::new(&Context::default(), name, text))
}

fn wait(colors: Colors) -> Colors {
    let start = Instant::now();
    while colors.is_busy() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "it takes too long"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    colors
}

/// The text with a mark at each part that has a colour.
fn show(colors: &Colors, text: &str) -> String {
    let mut look = colors.look();
    let show = |(index, line): (usize, &str)| {
        let (mut shown, mut at) = (String::new(), 0);
        for piece in look.line(index) {
            let mark = match piece.kind {
                Kind::Comment => "c",
                Kind::Keyword => "k",
                Kind::Text => "t",
                Kind::Number => "n",
                Kind::Function => "f",
                Kind::Type => "y",
                Kind::Name => "a",
                Kind::Heading => "h",
                Kind::Inserted => "+",
                Kind::Deleted => "-",
            };
            shown += &line[at..piece.range.start];
            shown += &format!("{mark}‹{}›", &line[piece.range.clone()]);
            at = piece.range.end;
        }
        shown + &line[at..]
    };
    text.lines()
        .enumerate()
        .map(show)
        .collect::<Vec<_>>()
        .join("\n")
}

#[track_caller]
fn check(name: &str, text: &str, expected: &str) {
    let shown = show(&colors(name, text), text);
    assert_eq!(shown, expected.trim_end(), "{name}:\n{shown}");
}

#[test]
fn words_have_the_colours_of_what_they_are() {
    check(
        "a.rs",
        r##"//! Doc
use std::fmt;
#[derive(Debug)]
pub struct Point<'a> { x: &'a str, y: Option<u32> }
impl Point<'_> { fn new() -> Self { let s = format!("a{x}\n"); self.call(3); Self::B } }
"##,
        r##"c‹//! Doc›
k‹use› std::fmt;
#[f‹derive›(Debug)]
k‹pub› k‹struct› y‹Point›<k‹'a›> { x: &k‹'a› k‹str›, y: y‹Option›<k‹u32›> }
k‹impl› y‹Point›<'_> { k‹fn› f‹new›() -> k‹Self› { k‹let› s = f‹format!›(t‹"a›n‹{x}\n›t‹"›); k‹self›.f‹call›(n‹3›); k‹Self›::B } }"##,
    );
    check(
        "a.c",
        r##"#include <stdio.h>
#define MAX 3
static int main(const char *name) { /* a
b */ printf("%s\n", name); return MAX + 0x1F; }
struct point { int x; };
"##,
        r##"k‹#include› t‹<stdio.h>›
k‹#define› y‹MAX› n‹3›
k‹static› k‹int› f‹main›(k‹const› k‹char› *name) { c‹/* a›
c‹b */› f‹printf›(t‹"›n‹%s\n›t‹"›, name); k‹return› MAX + n‹0x1F›; }
k‹struct› y‹point› { k‹int› x; };"##,
    );
    check(
        "a.py",
        r##"@decorator
class Shape(Base):
    """Doc"""
    def area(self, width: int = 3) -> float:
        # note
        return not self.w * len(f"{width} is\n") and None
"##,
        r##"@f‹decorator›
k‹class› y‹Shape›(y‹Base›):
    c‹"""Doc"""›
    k‹def› f‹area›(self, width: y‹int› = n‹3›) -> y‹float›:
        c‹# note›
        k‹return› k‹not› k‹self›.w * f‹len›(k‹f›t‹"›{width}t‹ is›n‹\n›t‹"›) k‹and› n‹None›"##,
    );
    check(
        "a.html",
        r##"<!-- c --><a href="x.html" class='b'>Hello &amp;</a>
<style>p { color: #fff; margin: 3px }</style>
<script>let a = `x ${b + 1}`; f(a) // hi</script>
"##,
        r##"c‹<!-- c -->›<a‹a› a‹href›=t‹"x.html"› a‹class›=t‹'b'›>Hello &n‹amp›;</a‹a›>
<a‹style›>a‹p› { a‹color›: n‹#fff›; a‹margin›: n‹3›k‹px› }</a‹style›>
<a‹script›>k‹let› a = t‹`x ›${b + n‹1›}t‹`›; f‹f›(a) c‹// hi›</a‹script›>"##,
    );
    check(
        "a.json",
        r##"{ "name": "ferro", "count": [1, true, null], "nested": { "a\n": -2.5e3 } }
"##,
        r##"{ a‹"name"›: t‹"ferro"›, a‹"count"›: [n‹1›, n‹true›, n‹null›], a‹"nested"›: { a‹"a\n"›: n‹-2.5e3› } }"##,
    );
    check(
        "a.toml",
        r##"# comment
[package]
name = "ferro"
edition = 2024
deps = { a = true }
"##,
        r##"c‹# comment›
[y‹package›]
a‹name› = t‹"ferro"›
a‹edition› = n‹2024›
a‹deps› = { a‹a› = n‹true› }"##,
    );
    check(
        "a.yml",
        r##"# comment
name: build
on: [push]
steps:
  - run: "make all" # why
    count: 3
"##,
        r##"c‹# comment›
a‹name›: t‹build›
n‹on›: [t‹push›]
a‹steps›:
  - a‹run›: t‹"make all"› c‹# why›
    a‹count›: n‹3›"##,
    );
    check(
        "a.sh",
        r##"#!/bin/sh
for f in *.txt; do echo "$f ${HOME}" | grep -v 'x'; done
"##,
        r##"c‹#!/bin/sh›
k‹for› f k‹in› *.txt; k‹do› f‹echo› t‹"›$ft‹ ›${HOME}t‹"› | f‹grep› -v t‹'x'›; k‹done›"##,
    );
    check(
        "a.sql",
        r##"SELECT name, count(*) FROM t WHERE a = 'x' -- why
"##,
        r##"k‹SELECT› name, f‹count›(*) k‹FROM› t k‹WHERE› a = t‹'x'› c‹-- why›"##,
    );
    check(
        "a.ini",
        r##"; note
[part]
key=value
"##,
        r##"c‹; note›
[h‹part›]
k‹key›=t‹value›"##,
    );
    check(
        "a.md",
        r##"# Title
Some **bold** and `code` and [link](https://a.example).
> quote
```rust
fn main() {}
```
"##,
        r##"h‹# Title›
Some **bold** and `t‹code›` and [link](f‹https://a.example›).
> quote
```n‹rust›
k‹fn› f‹main›() {}
```"##,
    );
    check(
        "a.diff",
        r##"--- a/x
+++ b/x
@@ -1,2 +1,2 @@
-old
+new
"##,
        r##"h‹--- a/x›
h‹+++ b/x›
f‹@@ -1,2 +1,2 @@›
-‹-old›
+‹+new›"##,
    );
    check(
        "a.bat",
        r##"@echo off
rem hello
set A=%B%
if exist x.txt goto end
"##,
        r##"@k‹echo› off
k‹rem›c‹ hello›
k‹set› A=%B%
k‹if› k‹exist› x.txt k‹goto› f‹end›"##,
    );
    check(
        "Dockerfile",
        r##"FROM debian:10
RUN apt-get update && echo "x"
"##,
        r##"k‹FROM› debian:y‹10›
k‹RUN ›apt-get update && echo t‹"x"›"##,
    );
}

#[test]
fn the_first_line_can_tell_what_a_text_is() {
    let syntax = |name: &str, text: &str| colors(name, text).syntax();
    assert_eq!(syntax("run", "#!/usr/bin/env python3\n"), Some("Python"));
    assert_eq!(syntax("data", "<?xml version=\"1.0\"?>\n"), Some("XML"));
    assert_eq!(syntax("MAKEFILE", ""), Some("Makefile"));
    assert_eq!(syntax("A.JSON", ""), Some("JSON"));
    assert_eq!(syntax("notes.txt", "if (a) return;\n"), None);
    assert_eq!(syntax("notes", ""), None);
}

#[test]
fn another_syntax_can_be_chosen() {
    let text = "fn main() {}\n";
    let colors = colors("notes.txt", text);
    assert_eq!(show(&colors, text), text.trim_end());
    assert!(names().contains(&"Rust") && !names().contains(&"Plain Text"));
    colors.set_syntax(Some("Rust"));
    let colors = wait(colors);
    assert_eq!(colors.syntax(), Some("Rust"));
    assert_eq!(show(&colors, text), "k‹fn› f‹main›() {}");
    colors.set_syntax(None);
    let colors = wait(colors);
    assert_eq!(
        (colors.syntax(), &*show(&colors, text)),
        (None, text.trim_end())
    );
}

/// After any change the colours are the same as if the text had always been like this.
#[test]
fn changes_have_the_right_colours() {
    let block = "/// Doc\npub fn a(b: &str) -> u32 {\n    let c = \"x\";\n    c.len() // d\n}\n\n";
    let mut text = block.repeat(60);
    let mut colors = colors("a.rs", &text);
    let new = [
        "/*", "*/", "\"", "\n", "x", "", "r#\"\n", "\"#", "// \n", "é\n\n",
    ];
    // Always the same numbers, which look as if there was no rule.
    let mut seed = 7_u64;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    for step in 0..120 {
        let at = text.floor_char_boundary(random(text.len()));
        let end = text.floor_char_boundary((at + random(30)).min(text.len()));
        text.replace_range(at..end.max(at), new[random(new.len())]);
        colors.set_text(&text);
        // Sometimes the next change comes before all is known.
        if random(3) > 0 {
            continue;
        }
        colors = wait(colors);
        let expected = self::colors("a.rs", &text);
        assert_eq!(show(&colors, &text), show(&expected, &text), "step {step}");
    }
}

#[test]
fn long_texts_are_not_slow() {
    let block = "    let c = call(\"x\", 3); // d\n".repeat(30);
    let mut text = format!("fn a() {{\n{block}}}\n").repeat(1000);
    let start = Instant::now();
    let colors = Colors::new(&Context::default(), "a.rs", &text);
    assert!(start.elapsed() < Duration::from_millis(500));
    // It has colours long before all of it was read.
    while colors.look().line(3).is_empty() {
        assert!(colors.is_busy());
        std::thread::sleep(Duration::from_millis(1));
    }
    let colors = wait(colors);
    let count = text.lines().count();
    assert!(!colors.look().line(count - 2).is_empty());

    // Typing something at the start does not mean that all is read again.
    let lines = |colors: &Colors, line: usize| colors.look().line(line).to_vec();
    let start = Instant::now();
    for _ in 0..20 {
        text.insert_str(10, "let ");
        colors.set_text(&text);
        while colors.is_busy() {
            assert!(start.elapsed() < Duration::from_secs(20));
        }
    }
    assert_eq!(lines(&colors, 1).len(), 20 + 5);
    assert_eq!(lines(&colors, count - 2).len(), 5);
}

#[test]
fn what_nobody_reads_has_no_colours() {
    let long = format!("fn a() {{ b(\"{}\") }}\nfn c() {{}}\n", "x".repeat(5000));
    let short = colors("a.rs", &long);
    assert!(short.look().line(0).is_empty() && !short.look().line(1).is_empty());

    let line = "fn a() {}\n";
    let count = MOST / line.len();
    let text = line.repeat(count + 10);
    // Only the first lines are read in this test, as all of them take a while.
    let colors = Colors::new(&Context::default(), "a.rs", &text);
    assert!(colors.look().line(count + 5).is_empty());
}

/// The packages have to contain them.
#[test]
fn the_licenses_of_all_syntaxes_are_known() {
    let mut licenses = BTreeMap::<String, Vec<String>>::new();
    for license in two_face::acknowledgement::listing().for_syntaxes() {
        let folder = license.rel_path.parent().unwrap().to_string_lossy();
        let name = folder
            .splitn(3, ['/', '\\'])
            .last()
            .unwrap()
            .replace('\\', "/");
        let lines = license.text.trim().lines().map(str::trim_end);
        let text = lines.collect::<Vec<_>>().join("\n");
        licenses.entry(text).or_default().push(name);
    }
    let mut licenses: Vec<_> = licenses.into_iter().collect();
    licenses.sort_by(|a, b| a.1.cmp(&b.1));
    let mut all =
        String::from("Descriptions of the syntax of programs and other texts, collected for bat\n");
    for (text, names) in licenses {
        all += &format!("\n{}\n{}\n\n{text}\n", "-".repeat(80), names.join(", "));
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/syntax-licenses.txt");
    let known = fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    if known != all {
        let new = Path::new(env!("CARGO_TARGET_TMPDIR")).join("syntax-licenses.txt");
        fs::write(&new, all).unwrap();
        panic!("{} has to be replaced by {}", path.display(), new.display());
    }
}
