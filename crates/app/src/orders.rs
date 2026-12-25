//! How lists are sorted.

use crate::visits::Visit;
use ferro_core::{Location, sort::Column};
use ferro_vfs::VPath;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::{cell::RefCell, rc::Rc};

/// What the user can sort by in every folder, with the names for files.
pub const COLUMNS: [(Column, &str); 4] = [
    (Column::Name, "name"),
    (Column::Extension, "extension"),
    (Column::Size, "size"),
    (Column::Modified, "modified"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Order {
    #[serde(serialize_with = "write", deserialize_with = "read")]
    pub column: Column,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub descending: bool,
}

fn write<S: Serializer>(column: &Column, serializer: S) -> Result<S::Ok, S::Error> {
    let known = COLUMNS.iter().find(|(known, _)| known == column);
    // Only lists of items from many folders have others, and those are not kept.
    serializer.serialize_str(known.unwrap_or(&COLUMNS[0]).1)
}

fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Column, D::Error> {
    let name = String::deserialize(deserializer)?;
    let known = COLUMNS.iter().find(|(_, known)| *known == name);
    let known = known.ok_or_else(|| D::Error::custom(format!("no column {name:?}")))?;
    Ok(known.0)
}

/// Reads an order that a newer version may have written. What this one does not know is no
/// reason to do without the rest of the file.
pub fn read_if_known<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Order, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(Order::deserialize(value).unwrap_or_default())
}

/// As many folders are remembered.
const LIMIT: usize = 1000;

/// A folder that is not in the usual order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// See [`Visit::server`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    server: String,
    path: VPath,
    #[serde(flatten)]
    order: Order,
}

impl Kept {
    fn is_for(&self, folder: &Visit) -> bool {
        let (kept, path) = (self.path.as_str(), folder.path.as_str());
        let is_same_path = match cfg!(windows) && folder.server.is_empty() {
            true => kept.eq_ignore_ascii_case(path),
            false => kept == path,
        };
        is_same_path && self.server == folder.server
    }
}

/// What is written down at the end. Unlike the settings, nobody would miss it much.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The one that was used last comes first.
    #[serde(default, deserialize_with = "read_known")]
    orders: Vec<Kept>,
}

/// Leaves out what this version does not know, such as columns of newer ones.
fn read_known<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Kept>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let known = values
        .into_iter()
        .filter_map(|value| Kept::deserialize(value).ok());
    Ok(known.take(LIMIT).collect())
}

/// How folders are sorted. All tabs share it.
#[derive(Clone, Default)]
pub struct Orders(Rc<RefCell<Known>>);

#[derive(Default)]
struct Known {
    usual: Order,
    /// Whether folders have an order of their own.
    keeps: bool,
    state: State,
    /// Whether it is not on the disk like this.
    is_new: bool,
}

impl Orders {
    pub fn new(usual: Order, keeps: bool, state: State) -> Self {
        Self(Rc::new(RefCell::new(Known {
            usual,
            keeps,
            state,
            is_new: false,
        })))
    }

    pub fn set(&self, usual: Order, keeps: bool) {
        let mut known = self.0.borrow_mut();
        (known.usual, known.keeps) = (usual, keeps);
    }

    pub fn usual(&self) -> Order {
        self.0.borrow().usual
    }

    /// Whether folders have an order of their own. If not, tabs have.
    pub fn keeps(&self) -> bool {
        self.0.borrow().keeps
    }

    pub fn count(&self) -> usize {
        self.0.borrow().state.orders.len()
    }

    /// What the user chose for a folder.
    pub fn of(&self, folder: &Location) -> Option<Order> {
        let folder = Visit::new(folder, false);
        let known = self.0.borrow();
        let mut orders = known.state.orders.iter();
        let kept = orders.find(|kept| kept.is_for(&folder))?;
        Some(kept.order)
    }

    pub fn remember(&self, folder: &Location, order: Order) {
        let folder = Visit::new(folder, false);
        let known = &mut *self.0.borrow_mut();
        known.is_new = true;
        let orders = &mut known.state.orders;
        orders.retain(|kept| !kept.is_for(&folder));
        orders.truncate(LIMIT - 1);
        let kept = Kept {
            server: folder.server,
            path: folder.path,
            order,
        };
        orders.insert(0, kept);
    }

    pub fn forget(&self, folder: &Location) {
        let folder = Visit::new(folder, false);
        let known = &mut *self.0.borrow_mut();
        let count = known.state.orders.len();
        known.state.orders.retain(|kept| !kept.is_for(&folder));
        known.is_new |= known.state.orders.len() < count;
    }

    pub fn forget_all(&self) {
        let known = &mut *self.0.borrow_mut();
        known.is_new |= !known.state.orders.is_empty();
        known.state.orders.clear();
    }

    /// Somebody went there, so it is not the first one to be forgotten.
    pub fn used(&self, folder: &Location) {
        let known = &mut *self.0.borrow_mut();
        if !known.keeps {
            return;
        }
        let folder = Visit::new(folder, false);
        let orders = &mut known.state.orders;
        if let Some(index @ 1..) = orders.iter().position(|kept| kept.is_for(&folder)) {
            orders[..=index].rotate_right(1);
            known.is_new = true;
        }
    }

    /// What has to be written down, once, if there is something new.
    pub fn take_changes(&self) -> Option<State> {
        let known = &mut *self.0.borrow_mut();
        std::mem::take(&mut known.is_new).then(|| known.state.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_written_with_the_names_of_columns() {
        let order = |column, descending| Order { column, descending };
        let write = |order: Order| serde_json::to_string(&order).unwrap();
        assert_eq!(write(Order::default()), r#"{"column":"name"}"#);
        let by_size = order(Column::Size, true);
        assert_eq!(write(by_size), r#"{"column":"size","descending":true}"#);
        for (column, _) in COLUMNS {
            for descending in [false, true] {
                let order = order(column, descending);
                assert_eq!(serde_json::from_str::<Order>(&write(order)).unwrap(), order);
            }
        }
        let unknown = r#"{"column":"owner","descending":true}"#;
        assert!(serde_json::from_str::<Order>(unknown).is_err());
        let mut unknown = serde_json::Deserializer::from_str(unknown);
        assert_eq!(read_if_known(&mut unknown).unwrap(), Order::default());
    }

    fn place(path: &str) -> Location {
        crate::pane::local(VPath::new(path))
    }

    const BY_SIZE: Order = Order {
        column: Column::Size,
        descending: true,
    };

    #[test]
    fn the_folders_that_were_not_used_for_long_are_forgotten() {
        let orders = Orders::new(Order::default(), true, State::default());
        assert_eq!(orders.of(&place("/a")), None);
        assert!(orders.take_changes().is_none());
        orders.remember(&place("/a"), BY_SIZE);
        orders.remember(&place("/a"), BY_SIZE);
        orders.remember(&place("/A"), Order::default());
        assert_eq!(orders.of(&place("/a/b")), None);
        assert!(orders.take_changes().is_some());
        assert!(orders.take_changes().is_none(), "it is known now");

        for index in 0..LIMIT - 1 {
            orders.remember(&place(&format!("/{index}")), BY_SIZE);
            orders.used(&place("/a"));
        }
        assert_eq!(orders.count(), LIMIT);
        assert_eq!(orders.of(&place("/a")), Some(BY_SIZE));
        assert_eq!(orders.of(&place("/A")), None, "it is the oldest one");
        orders.take_changes();
        orders.used(&place("/a"));
        orders.used(&place("/nothing"));
        assert!(orders.take_changes().is_none(), "nothing is different");
        orders.forget(&place("/a"));
        orders.forget(&place("/a"));
        assert_eq!(orders.of(&place("/a")), None);
        assert_eq!(orders.count(), LIMIT - 1);
        orders.forget_all();
        assert_eq!(orders.count(), 0);
        assert_eq!(orders.take_changes(), Some(State::default()));
    }

    #[test]
    fn files_with_everything_unknown_are_read() {
        let text = r#"{
            "colour": "red",
            "orders": [
                {"path": "/a", "column": "size", "descending": true, "then": "name"},
                {"path": "/b", "column": "owner"},
                {"server": "ftp://a.example", "path": "/a", "column": "modified"},
                {"path": 7}, null, "x"
            ]
        }"#;
        let state: State = serde_json::from_str(text).unwrap();
        assert_eq!(state.orders.len(), 2);
        assert_eq!(state.orders[1].server, "ftp://a.example");
        let orders = Orders::new(Order::default(), true, state.clone());
        assert_eq!(orders.of(&place("/a")), Some(BY_SIZE));
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<State>(&text).unwrap(), state);
        assert_eq!(
            serde_json::from_str::<State>("{}").unwrap(),
            State::default()
        );
    }

    #[test]
    fn a_full_file_does_not_slow_down_the_start() {
        let orders = Orders::new(Order::default(), true, State::default());
        for index in 0..LIMIT {
            let path = format!("/data/projects/a rather long name/{index}/with/more/inside");
            orders.remember(&place(&path), BY_SIZE);
        }
        let text = serde_json::to_string_pretty(&orders.take_changes().unwrap()).unwrap();
        let start = std::time::Instant::now();
        let state: State = serde_json::from_str(&text).unwrap();
        let orders = Orders::new(Order::default(), true, state);
        assert_eq!(orders.of(&place("/nothing")), None);
        assert!(start.elapsed().as_millis() < 100, "{:?}", start.elapsed());
    }
}
