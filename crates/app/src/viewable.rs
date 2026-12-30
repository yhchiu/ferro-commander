//! Which files the viewer can show, as far as their names tell. Nothing is read for that.

use crate::{markdown::is_markdown, picture::is_picture, syntax};
use ferro_vfs::{Entry, Kind};

/// Files that should do something else than show their text, or that have better programs.
pub const EXCEPTIONS: &str = "*.htm; *.html; *.xhtml; *.shtml; *.bat; *.cmd; *.js; *.vbs; \
                              *.reg; *.inf; *.desktop; *.csv; *.tsv";

/// Texts of any size.
const TEXTS: &[&str] = &[
    "txt", "text", "log", "nfo", "ini", "cfg", "conf", "srt", "json", "xml", "yaml", "yml", "toml",
    "sql", "csv", "tsv", "diff", "patch", "vbs", "ps1", "psm1",
];

/// The usual names of texts without an ending.
const NAMES: &[&str] = &[
    "authors",
    "changelog",
    "changes",
    "contributing",
    "contributors",
    "copying",
    "copyright",
    "credits",
    "install",
    "license",
    "licence",
    "maintainers",
    "news",
    "notice",
    "readme",
    "thanks",
    "todo",
    "version",
];

/// Endings that languages share with files of other programs, which are more common.
const OTHERS: &[&str] = &[
    "dds", "dot", "eml", "fasl", "mbx", "msg", "pub", "sig", "url", "vhd", "wks",
];

/// Nobody writes more source code than this into one file, but videos can end in `.ts`, too.
const LARGEST: u64 = 4 << 20;

pub fn is_viewable(entry: &Entry) -> bool {
    if !matches!(entry.kind, Kind::File | Kind::LinkToFile) {
        // Reading from pipes waits for somebody to write into them.
        return false;
    }
    if is_picture(entry) || is_markdown(&entry.name) {
        return true;
    }
    let name = entry.name.to_ascii_lowercase();
    let Some((_, end)) = name.rsplit_once('.') else {
        return NAMES.contains(&&*name) || is_source(entry, &name);
    };
    TEXTS.contains(&end) || !OTHERS.contains(&end) && is_source(entry, end)
}

fn is_source(entry: &Entry, end: &str) -> bool {
    /// Shorter names without an ending can be anything.
    const SHORTEST: usize = 5;
    let has_end = entry.name.contains('.');
    entry.size <= LARGEST
        && (syntax::is_known(&entry.name) && (has_end || entry.name.len() >= SHORTEST)
            || has_end && syntax::is_known(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_shown(name: &str) -> bool {
        is_viewable(&Entry::new(name, Kind::File))
    }

    #[test]
    fn names_tell_what_can_be_shown() {
        for name in [
            "a.png",
            "B.JPG",
            "c.svg",
            "read me.md",
            "a.txt",
            "A.TXT",
            "x.log",
            "main.rs",
            "Main.JAVA",
            "a.b.py",
            "page.html",
            "run.bat",
            "Makefile",
            "Dockerfile",
            "CMakeLists.txt",
            ".gitignore",
            ".bashrc",
            "README",
            "LICENSE",
            "Cargo.lock",
            "字幕.srt",
            "a.ts",
            "a.conf",
            "table.csv",
        ] {
            assert!(is_shown(name), "{name}");
        }
        for name in [
            "a",
            "e",
            "go",
            "a.zip",
            "a.pdf",
            "a.docx",
            "song.mp3",
            "film.mkv",
            "setup.exe",
            "a.",
            "a.xyz",
            "template.dot",
            "leaflet.pub",
            "mail.msg",
            "disk.vhd",
            "a.txt.gz",
            "a.png~",
            "txt",
            "",
        ] {
            assert!(!is_shown(name), "{name}");
        }
    }

    #[test]
    fn videos_and_folders_are_no_source_code() {
        let file = |name: &str, kind, size| Entry {
            size,
            ..Entry::new(name, kind)
        };
        assert!(is_viewable(&file("a.ts", Kind::File, 100_000)));
        assert!(!is_viewable(&file("a.ts", Kind::File, 3 << 30)));
        // Texts and pictures can have any size.
        assert!(is_viewable(&file("a.log", Kind::File, 3 << 30)));
        assert!(is_viewable(&file("a.png", Kind::File, 3 << 30)));
        assert!(is_viewable(&file("a.txt", Kind::LinkToFile, 1)));
        assert!(!is_viewable(&file("a.txt", Kind::Dir, 0)));
        assert!(!is_viewable(&file("a.txt", Kind::LinkToDir, 0)));
        assert!(!is_viewable(&file("a.txt", Kind::Other, 0)));
    }
}
