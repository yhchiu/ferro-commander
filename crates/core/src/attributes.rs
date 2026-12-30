//! Attributes that many items get at once.

use ferro_vfs::{Entry, ErrorKind, Kind, MetaChange, Result, VfsError};

/// All permission bits, with the special ones.
pub const ALL_BITS: u32 = 0o7777;

/// Unix permissions like `rwxr-xr-x`.
pub fn permissions(mode: u32) -> String {
    (0..9)
        .rev()
        .map(|bit| {
            if mode & (1 << bit) == 0 {
                '-'
            } else {
                ['x', 'w', 'r'][bit % 3]
            }
        })
        .collect()
}

/// Attributes of Windows, with the letters that its Explorer has for them, like `RHA`.
pub fn letters(attributes: u32) -> String {
    const LETTERS: [(u32, char); 12] = [
        (0x1, 'R'),
        (0x2, 'H'),
        (0x4, 'S'),
        (0x10, 'D'),
        (0x20, 'A'),
        (0x100, 'T'),
        (0x200, 'P'),
        (0x400, 'L'),
        (0x800, 'C'),
        (0x1000, 'O'),
        (0x2000, 'I'),
        (0x4000, 'E'),
    ];
    let set = LETTERS.iter().filter(|(bit, _)| attributes & bit != 0);
    set.map(|(_, letter)| letter).collect()
}

/// Which items something is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    All,
    Files,
    Folders,
}

/// What to change. Everything else stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attributes {
    /// The permission bits that change.
    pub mask: u32,
    /// What they become. Has no other bits.
    pub bits: u32,
    /// Milliseconds since the Unix epoch.
    pub modified: Option<i64>,
    /// Only for files. On folders, Windows uses this mark for something else.
    pub readonly: Option<bool>,
    pub hidden: Option<bool>,
    /// Whether this is also for everything in the folders. The choice goes for the folders
    /// themselves too.
    pub inside: Option<Which>,
}

impl Attributes {
    /// Whether something with these permissions gets others.
    fn mode(&self, old: Option<u32>) -> Result<Option<u32>> {
        if self.mask == 0 {
            return Ok(None);
        }
        let new = match old {
            Some(old) => old & ALL_BITS & !self.mask | self.bits,
            // There is nothing that could stay as it is.
            None if self.mask == ALL_BITS => self.bits,
            None => {
                let reason = "its permissions are unknown";
                return Err(VfsError::new(ErrorKind::Unsupported, reason));
            }
        };
        Ok(Some(new).filter(|new| old.map(|old| old & ALL_BITS) != Some(*new)))
    }

    /// What has to change about one item.
    pub fn change(&self, entry: &Entry) -> Result<MetaChange> {
        let is_meant = match (self.inside, entry.kind) {
            // It would be the target that changes, wherever that is.
            (_, Kind::LinkToFile | Kind::LinkToDir) => false,
            (Some(Which::Files), Kind::Dir) => false,
            (Some(Which::Folders), kind) => kind == Kind::Dir,
            _ => true,
        };
        if !is_meant {
            return Ok(MetaChange::default());
        }
        let readonly = self.readonly.filter(|_| entry.kind != Kind::Dir);
        Ok(MetaChange {
            modified: self.modified.filter(|time| entry.modified != Some(*time)),
            mode: self.mode(entry.mode)?,
            readonly: readonly.filter(|mark| entry.readonly != *mark),
            hidden: self.hidden.filter(|mark| entry.hidden != *mark),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: Kind, mode: u32) -> Entry {
        Entry {
            mode: Some(mode),
            modified: Some(1000),
            ..Entry::new("a", kind)
        }
    }

    #[test]
    fn permissions_and_attributes_have_letters() {
        assert_eq!(permissions(0o754), "rwxr-xr--");
        assert_eq!(permissions(0), "---------");
        assert_eq!(letters(0x23), "RHA");
        assert_eq!(letters(0), "");
    }

    #[test]
    fn only_what_is_different_changes() {
        let all = Attributes {
            mask: 0o111,
            bits: 0o100,
            modified: Some(1000),
            readonly: Some(false),
            hidden: Some(true),
            inside: None,
        };
        let expected = MetaChange {
            mode: Some(0o744),
            hidden: Some(true),
            ..MetaChange::default()
        };
        assert_eq!(all.change(&entry(Kind::File, 0o655)).unwrap(), expected);
        let expected = MetaChange {
            hidden: Some(true),
            ..MetaChange::default()
        };
        assert_eq!(all.change(&entry(Kind::File, 0o744)).unwrap(), expected);
    }

    #[test]
    fn unknown_permissions_can_only_be_replaced() {
        let unknown = Entry::new("a", Kind::File);
        let some = Attributes {
            mask: 0o222,
            ..Attributes::default()
        };
        assert_eq!(
            some.change(&unknown).unwrap_err().kind,
            ErrorKind::Unsupported
        );
        let all = Attributes {
            mask: ALL_BITS,
            bits: 0o640,
            ..Attributes::default()
        };
        assert_eq!(all.change(&unknown).unwrap().mode, Some(0o640));
    }

    #[test]
    fn some_items_are_left_out() {
        let is_meant = |inside, kind| {
            let attributes = Attributes {
                mask: 0o777,
                bits: 0o700,
                inside,
                ..Attributes::default()
            };
            attributes
                .change(&entry(kind, 0o644))
                .unwrap()
                .mode
                .is_some()
        };
        for inside in [None, Some(Which::All)] {
            assert!(is_meant(inside, Kind::File) && is_meant(inside, Kind::Dir));
            assert!(!is_meant(inside, Kind::LinkToFile) && !is_meant(inside, Kind::LinkToDir));
        }
        assert!(is_meant(Some(Which::Files), Kind::File));
        assert!(!is_meant(Some(Which::Files), Kind::Dir));
        assert!(is_meant(Some(Which::Folders), Kind::Dir));
        assert!(!is_meant(Some(Which::Folders), Kind::File));
    }

    #[test]
    fn folders_are_never_read_only() {
        let attributes = Attributes {
            readonly: Some(true),
            inside: Some(Which::All),
            ..Attributes::default()
        };
        let change = |kind| attributes.change(&entry(kind, 0o644)).unwrap().readonly;
        assert_eq!((change(Kind::File), change(Kind::Dir)), (Some(true), None));
    }
}
