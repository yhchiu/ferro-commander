//! How lists are sorted.

use ferro_core::sort::Column;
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

/// What all tabs know about the orders of folders.
#[derive(Clone, Default)]
pub struct Orders(Rc<RefCell<Known>>);

#[derive(Default)]
struct Known {
    usual: Order,
}

impl Orders {
    pub fn new(usual: Order) -> Self {
        Self(Rc::new(RefCell::new(Known { usual })))
    }

    pub fn usual(&self) -> Order {
        self.0.borrow().usual
    }

    pub fn set_usual(&self, usual: Order) {
        self.0.borrow_mut().usual = usual;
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
}
