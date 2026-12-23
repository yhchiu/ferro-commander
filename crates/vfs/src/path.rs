use serde::{Deserialize, Serialize};
use std::fmt;

/// A normalised, absolute path inside one file system.
///
/// It starts with `/`, contains no empty, `.` or `..` segments, and has no
/// trailing slash except for the root itself.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct VPath(String);

impl VPath {
    pub fn root() -> Self {
        Self("/".into())
    }

    /// Builds a path from any slash-separated text, resolving `.` and `..`.
    pub fn new(text: &str) -> Self {
        let mut segments: Vec<&str> = Vec::new();
        for segment in text.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    segments.pop();
                }
                name => segments.push(name),
            }
        }
        Self(format!("/{}", segments.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0 == "/"
    }

    /// Appends one name, which must not contain a slash.
    pub fn child(&self, name: &str) -> Self {
        debug_assert!(
            !name.contains('/') && !name.is_empty(),
            "not a file name: {name:?}"
        );
        if self.is_root() {
            Self(format!("/{name}"))
        } else {
            Self(format!("{}/{name}", self.0))
        }
    }

    /// Resolves relative text such as `../music` against this path. Absolute
    /// text replaces it.
    pub fn resolve(&self, text: &str) -> Self {
        if text.starts_with('/') {
            Self::new(text)
        } else {
            Self::new(&format!("{}/{text}", self.0))
        }
    }

    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        match self.0.rfind('/') {
            Some(0) | None => Some(Self::root()),
            Some(slash) => Some(Self(self.0[..slash].into())),
        }
    }

    /// The last segment, or `None` for the root.
    pub fn name(&self) -> Option<&str> {
        self.0.rsplit('/').next().filter(|name| !name.is_empty())
    }

    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|segment| !segment.is_empty())
    }

    /// Whether this path is `ancestor` or lies below it.
    pub fn starts_with(&self, ancestor: &VPath) -> bool {
        ancestor.is_root()
            || self
                .0
                .strip_prefix(&ancestor.0)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// Where this is after `from` was renamed to `to`, if that changes it.
    pub fn moved(&self, from: &VPath, to: &VPath) -> Option<Self> {
        let rest = self.relative_to(from)?;
        Some(if rest.is_empty() {
            to.clone()
        } else {
            to.resolve(rest)
        })
    }

    /// The part below `ancestor`, without a leading slash.
    pub fn relative_to(&self, ancestor: &VPath) -> Option<&str> {
        self.starts_with(ancestor).then(|| {
            if ancestor.is_root() {
                &self.0[1..]
            } else {
                self.0[ancestor.0.len()..].trim_start_matches('/')
            }
        })
    }
}

impl Default for VPath {
    fn default() -> Self {
        Self::root()
    }
}

impl From<String> for VPath {
    fn from(text: String) -> Self {
        Self::new(&text)
    }
}

impl From<VPath> for String {
    fn from(path: VPath) -> Self {
        path.0
    }
}

impl fmt::Display for VPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::names::display(&self.0))
    }
}

impl fmt::Debug for VPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalised() {
        for (input, expected) in [
            ("", "/"),
            ("/", "/"),
            ("a//b/", "/a/b"),
            ("/a/./b/../c", "/a/c"),
            ("/../..", "/"),
            ("/C:/Users", "/C:/Users"),
        ] {
            assert_eq!(VPath::new(input).as_str(), expected, "{input:?}");
        }
    }

    #[test]
    fn deserialising_normalises_too() {
        let path: VPath = String::from("/a/../../etc").into();
        assert_eq!(path.as_str(), "/etc");
    }

    #[test]
    fn navigation() {
        let path = VPath::new("/a/b");
        assert_eq!(path.name(), Some("b"));
        assert_eq!(path.parent(), Some(VPath::new("/a")));
        assert_eq!(VPath::new("/a").parent(), Some(VPath::root()));
        assert_eq!(VPath::root().parent(), None);
        assert_eq!(VPath::root().name(), None);
        assert_eq!(VPath::root().child("x").as_str(), "/x");
        assert_eq!(path.resolve("../c").as_str(), "/a/c");
        assert_eq!(path.resolve("/etc").as_str(), "/etc");
    }

    #[test]
    fn paths_follow_renamed_folders() {
        let (from, to) = (VPath::new("/a/b"), VPath::new("/a/x"));
        let moved = |path| VPath::new(path).moved(&from, &to);
        assert_eq!(moved("/a/b"), Some(to.clone()));
        assert_eq!(moved("/a/b/c/d"), Some(VPath::new("/a/x/c/d")));
        assert_eq!(moved("/a/bc"), None);
        assert_eq!(moved("/a"), None);
    }

    #[test]
    fn ancestry_respects_segment_borders() {
        let a = VPath::new("/a");
        assert!(VPath::new("/a/b").starts_with(&a));
        assert!(a.starts_with(&a));
        assert!(!VPath::new("/ab").starts_with(&a));
        assert_eq!(VPath::new("/a/b/c").relative_to(&a), Some("b/c"));
        assert_eq!(VPath::new("/a/b").relative_to(&VPath::root()), Some("a/b"));
        assert_eq!(a.relative_to(&VPath::new("/b")), None);
    }
}
