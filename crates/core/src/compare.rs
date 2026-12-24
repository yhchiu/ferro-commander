//! Comparing the contents of two folders.

use ferro_vfs::Entry;
use std::collections::{HashMap, HashSet};

/// Names of the items worth copying to the other side.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub left: HashSet<String>,
    pub right: HashSet<String>,
}

/// Finds items that exist on one side only, and files that are newer there. If
/// it is impossible to tell which one of two different files is newer, both are
/// reported.
pub fn compare(left: &[Entry], right: &[Entry]) -> Differences {
    let others: HashMap<&str, &Entry> = right.iter().map(|e| (e.name.as_str(), e)).collect();
    let mut result = Differences::default();
    let mut common = HashSet::new();
    for entry in left {
        let Some(other) = others.get(entry.name.as_str()) else {
            result.left.insert(entry.name.clone());
            continue;
        };
        common.insert(entry.name.as_str());
        let folders = (entry.kind.is_dir_like(), other.kind.is_dir_like());
        let (left_newer, right_newer) = match folders {
            (true, true) => (false, false),
            (false, false) => newer(entry, other),
            _ => (true, true),
        };
        if left_newer {
            result.left.insert(entry.name.clone());
        }
        if right_newer {
            result.right.insert(entry.name.clone());
        }
    }
    let only_right = right.iter().filter(|e| !common.contains(&*e.name));
    result.right.extend(only_right.map(|e| e.name.clone()));
    result
}

/// Which of two files was changed later. Both means that they differ, but nobody can tell.
pub(crate) fn newer(left: &Entry, right: &Entry) -> (bool, bool) {
    let same_size = left.size == right.size;
    let (Some(a), Some(b)) = (left.modified, right.modified) else {
        return (!same_size, !same_size);
    };
    // FAT stores even seconds, and some servers tell only the minute.
    let whole_minutes = a % 60_000 == 0 || b % 60_000 == 0;
    let tolerance = if whole_minutes { 60_000 } else { 2_000 };
    if (a - b).abs() <= tolerance {
        (!same_size, !same_size)
    } else {
        (a > b, b > a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    #[test]
    fn differences_are_found() {
        let file = |name: &str, size, seconds: Option<i64>| Entry {
            size,
            modified: seconds.map(|s| s * 1000),
            ..Entry::new(name, Kind::File)
        };
        let left = [
            file("same", 1, Some(1001)),
            file("rounded", 1, Some(1001)),
            file("newer left", 1, Some(2001)),
            file("newer right", 1, Some(1001)),
            file("other size", 1, Some(1001)),
            file("no time", 1, None),
            file("only left", 1, Some(1001)),
            Entry::new("folder", Kind::Dir),
            Entry::new("folder or file", Kind::Dir),
        ];
        let right = [
            file("same", 1, Some(1001)),
            file("rounded", 1, Some(1003)),
            file("newer left", 9, Some(1001)),
            file("newer right", 1, Some(2001)),
            file("other size", 2, Some(1001)),
            file("no time", 1, Some(5)),
            file("only right", 1, Some(1001)),
            Entry::new("folder", Kind::Dir),
            file("folder or file", 0, None),
        ];
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
        assert_eq!(
            compare(&left, &right),
            Differences {
                left: set(&["newer left", "other size", "only left", "folder or file"]),
                right: set(&["newer right", "other size", "only right", "folder or file"]),
            }
        );
    }
}
