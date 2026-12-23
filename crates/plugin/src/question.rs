//! Questions that come up while a plugin connects, such as whether to trust a
//! server that is seen for the first time, or a code from the user's phone.

use crate::{Field, Text};
use ferro_vfs::{ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Something only the user can decide or knows.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Question {
    /// A few words, such as "Unknown server".
    pub title: Text,
    /// What the user should know before answering.
    #[serde(default)]
    pub text: Text,
    /// Something to compare letter by letter, such as a fingerprint.
    #[serde(default)]
    pub detail: String,
    /// Whether going on could do harm.
    #[serde(default)]
    pub is_risky: bool,
    /// What to fill in. If the key is one of the connection form, the value is
    /// put there too, so that it can be kept like the others.
    #[serde(default)]
    pub fields: Vec<Field>,
    /// Values for the connection form if the user goes on. They need not be
    /// fields of it, and come back with every later request.
    #[serde(default)]
    pub remember: BTreeMap<String, String>,
    /// The words on the button for going on. May be empty.
    #[serde(default)]
    pub accept: Text,
}

/// The user goes on, and has filled in the fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Answer {
    pub values: BTreeMap<String, String>,
}

impl Answer {
    /// The value of a field exactly as typed, or an empty string.
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }
}

/// Whoever answers questions.
pub trait User: Send + Sync {
    /// Asks and waits. Fails with [`ErrorKind::Cancelled`] if the user does not
    /// want to go on.
    fn ask(&self, question: &Question) -> Result<Answer>;
}

/// Goes on with nothing that needs an answer.
pub struct Nobody;

impl User for Nobody {
    fn ask(&self, _question: &Question) -> Result<Answer> {
        Err(ErrorKind::Cancelled.into())
    }
}
