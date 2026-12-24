//! Secrets of connections, which plugins may replace as long as they are connected.

use crate::secrets::Secrets;
use ferro_plugin::Keeper;
use ferro_vfs::{Result, VfsError};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// What must not be written into a file, by its key.
pub type Secret = BTreeMap<String, String>;

/// The secret of one site. It is always in the memory, and in the keyring if the user
/// wants that. Whatever has to do with the keyring can take long.
pub struct Keeping {
    site: u64,
    secrets: Arc<dyn Secrets>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    secret: Secret,
    /// What the keyring shows to the user, if the secret belongs there.
    name: Option<String>,
    /// Whether the keyring does not have it like this.
    is_new: bool,
}

impl State {
    /// Values that are empty are removed.
    fn add(&mut self, values: &Secret) {
        for (key, value) in values {
            let old = if value.is_empty() {
                self.secret.remove(key)
            } else {
                self.secret.insert(key.clone(), value.clone())
            };
            self.is_new |= old.unwrap_or_default() != *value;
        }
    }
}

impl Keeping {
    pub fn new(site: u64, secrets: Arc<dyn Secrets>) -> Self {
        Self {
            site,
            secrets,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins with something that was typed.
    pub fn start(&self, secret: Secret) {
        let mut state = self.state();
        (state.secret, state.is_new) = (secret, true);
    }

    /// Begins with what the keyring has. Changes go there from now on.
    pub fn load(&self, name: String) -> Result<Secret> {
        let mut state = self.state();
        let text = self.secrets.load(self.site)?.unwrap_or_default();
        state.secret = serde_json::from_str(&text).unwrap_or_default();
        state.name = Some(name);
        Ok(state.secret.clone())
    }

    pub fn secret(&self) -> Secret {
        self.state().secret.clone()
    }

    /// Whether the keyring does not have it, or not like this.
    pub fn is_new(&self) -> bool {
        self.state().is_new
    }

    pub fn is_empty(&self) -> bool {
        self.state().secret.values().all(String::is_empty)
    }

    /// Adds answers of the user. They are not in the keyring yet.
    pub fn add(&self, values: &Secret) {
        self.state().add(values);
    }

    fn write(&self, state: &mut State) -> Result<()> {
        let Some(name) = state.name.as_ref().filter(|_| state.is_new) else {
            return Ok(());
        };
        let text = serde_json::to_string(&state.secret);
        let text = text.map_err(|error| VfsError::other(error.to_string()))?;
        let name = format!("Ferro Commander: {name}");
        self.secrets.save(self.site, &name, &text)?;
        state.is_new = false;
        Ok(())
    }

    /// Puts the secret into the keyring, or another one in its place. Changes go there
    /// from now on.
    pub fn save(&self, name: String, secret: Option<Secret>) -> Result<()> {
        let mut state = self.state();
        state.name = Some(name);
        if let Some(secret) = secret {
            (state.secret, state.is_new) = (secret, true);
        }
        self.write(&mut state)
    }

    /// Leaves the keyring alone from now on.
    pub fn stop(&self) {
        let mut state = self.state();
        (state.name, state.is_new) = (None, true);
    }
}

impl Keeper for Keeping {
    fn keep(&self, secrets: &Secret) -> Result<()> {
        let mut state = self.state();
        state.add(secrets);
        let result = self.write(&mut state);
        if let Err(error) = &result {
            log::warn!("a new secret could not be kept: {error}");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::ErrorKind;

    /// A keyring that may be locked.
    #[derive(Default)]
    struct Ring {
        text: Mutex<Option<String>>,
        writes: Mutex<u32>,
        is_locked: Mutex<bool>,
    }

    impl Secrets for Ring {
        fn load(&self, _: u64) -> Result<Option<String>> {
            Ok(self.text.lock().unwrap().clone())
        }
        fn save(&self, _: u64, _: &str, secret: &str) -> Result<()> {
            if *self.is_locked.lock().unwrap() {
                return Err(ErrorKind::Cancelled.into());
            }
            *self.writes.lock().unwrap() += 1;
            *self.text.lock().unwrap() = Some(secret.to_owned());
            Ok(())
        }
        fn remove(&self, _: u64) -> Result<()> {
            *self.text.lock().unwrap() = None;
            Ok(())
        }
    }

    fn secret(values: &[(&str, &str)]) -> Secret {
        let values = values.iter();
        values
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn text(ring: &Ring) -> String {
        ring.text.lock().unwrap().clone().unwrap_or_default()
    }

    #[test]
    fn new_secrets_wait_until_the_site_is_saved() {
        let ring = Arc::new(Ring::default());
        let keeping = Keeping::new(1, ring.clone());
        keeping.start(secret(&[("password", "p")]));
        keeping.keep(&secret(&[("token", "1")])).unwrap();
        assert_eq!(text(&ring), "");
        keeping.save("name".into(), None).unwrap();
        assert_eq!(text(&ring), r#"{"password":"p","token":"1"}"#);
        // Now they do not wait anymore.
        keeping.keep(&secret(&[("token", "2")])).unwrap();
        assert_eq!(text(&ring), r#"{"password":"p","token":"2"}"#);
        keeping.keep(&secret(&[("token", "")])).unwrap();
        assert_eq!(text(&ring), r#"{"password":"p"}"#);
        keeping.stop();
        ring.remove(1).unwrap();
        keeping.keep(&secret(&[("token", "3")])).unwrap();
        assert_eq!(text(&ring), "");
        // The user has changed their mind.
        keeping.save("name".into(), None).unwrap();
        assert_eq!(text(&ring), r#"{"password":"p","token":"3"}"#);
    }

    #[test]
    fn the_keyring_is_written_only_if_something_is_new() {
        let ring = Arc::new(Ring::default());
        *ring.text.lock().unwrap() = Some(r#"{"token":"1"}"#.into());
        let keeping = Keeping::new(1, ring.clone());
        assert_eq!(keeping.load("name".into()).unwrap()["token"], "1");
        keeping.keep(&secret(&[("token", "1")])).unwrap();
        keeping.save("other name".into(), None).unwrap();
        assert_eq!(*ring.writes.lock().unwrap(), 0);
        *ring.is_locked.lock().unwrap() = true;
        let refusal = keeping.keep(&secret(&[("token", "2")])).unwrap_err();
        assert_eq!(refusal.kind, ErrorKind::Cancelled);
        assert_eq!(keeping.secret()["token"], "2");
        *ring.is_locked.lock().unwrap() = false;
        keeping.keep(&secret(&[("token", "2")])).unwrap();
        assert_eq!(text(&ring), r#"{"token":"2"}"#);
        assert_eq!(*ring.writes.lock().unwrap(), 1);
    }
}
