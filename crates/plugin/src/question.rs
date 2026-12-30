//! What a plugin wants from the user while it connects: an answer, such as whether to
//! trust a server that is seen for the first time, or a login in the browser.

use crate::{Field, Text};
use ferro_vfs::{ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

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
    /// Set by [`User::may_copy`]. There is nothing else to show then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies: Option<u64>,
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

/// Something the user has to do in the browser, such as logging in.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Page {
    /// A few words, such as "Log in to files.example".
    pub title: Text,
    /// What the user should know meanwhile. May be empty.
    #[serde(default)]
    pub text: Text,
    /// Where the page is. Begins with `https://` or `http://`.
    pub address: String,
}

/// Whoever answers questions.
pub trait User: Send + Sync {
    /// Asks and waits. Fails with [`ErrorKind::Cancelled`] if the user does not
    /// want to go on.
    fn ask(&self, question: &Question) -> Result<Answer>;

    /// Asks before a file is copied to this computer only so that it can be read, and says
    /// how large it is. The program knows from which size on somebody minds, how much room
    /// there is, and shows how far it is. Fails like [`User::ask`], or if there is not
    /// enough room.
    fn may_copy(&self, _bytes: u64) -> Result<()> {
        Ok(())
    }

    /// Opens a page in the browser, and waits until `is_done`, which is called several
    /// times a second. Fails with [`ErrorKind::Cancelled`] if the user does not want to
    /// wait, and with [`ErrorKind::Unsupported`] if there is no browser.
    fn browse(&self, _page: &Page, _is_done: &mut dyn FnMut() -> bool) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    /// Keeps secrets for the next connection, if that is possible.
    fn keeper(&self) -> Option<Arc<dyn Keeper>> {
        None
    }
}

/// Keeps what a plugin got from a server instead of a password. A plugin can use it as
/// long as the session exists, because servers may replace such a secret at any time.
pub trait Keeper: Send + Sync {
    /// Adds the values to every later request for the same connection. Each one stays
    /// until another one takes its place, and is forgotten if that is empty.
    fn keep(&self, secrets: &BTreeMap<String, String>) -> Result<()>;
}

/// Goes on with nothing that needs an answer.
pub struct Nobody;

impl User for Nobody {
    fn ask(&self, _question: &Question) -> Result<Answer> {
        Err(ErrorKind::Cancelled.into())
    }
}
