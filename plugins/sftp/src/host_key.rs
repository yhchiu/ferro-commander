//! Whether a server is the one it claims to be.

use crate::Settings;
use ferro_plugin::{Question, Text};
use russh::{
    client,
    keys::{Algorithm, HashAlg, PublicKey, PublicKeyOrCertificate, known_hosts},
};
use std::sync::{Arc, Mutex, PoisonError};

/// Key of the value that keeps the trusted key. It names the server, so it does not
/// apply anymore when the user changes the address.
pub const TRUSTED_KEY: &str = "trusted_host_key";

/// What is known about the key of a server.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// Accepted by the user, in the form that [`describe`] gives.
    accepted: Option<String>,
    /// From the file of OpenSSH.
    listed: Vec<PublicKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Trusted,
    /// Never seen, with a description of the key.
    Unknown(String),
    /// Another one than before.
    Changed {
        before: String,
        now: String,
    },
}

/// Names a key: its type and its fingerprint.
fn describe(key: &PublicKey) -> String {
    format!(
        "{} {}",
        family(&key.algorithm()),
        key.fingerprint(HashAlg::Sha256)
    )
}

/// The type of a key, without how it signs.
fn family(algorithm: &Algorithm) -> String {
    match algorithm {
        Algorithm::Rsa { .. } => "ssh-rsa".to_owned(),
        other => other.as_str().to_owned(),
    }
}

impl Known {
    /// `trusted` is the value of [`TRUSTED_KEY`].
    pub fn new(settings: &Settings, trusted: &str) -> Self {
        let accepted = trusted
            .strip_prefix(&settings.address())
            .map(|key| key.trim().to_owned());
        let file = settings.ssh_folder.as_ref().map(|f| f.join("known_hosts"));
        let listed = file.map(|file| {
            known_hosts::known_host_keys_path(&settings.host, settings.port, file).unwrap_or_else(
                |error| {
                    log::warn!("cannot read known_hosts: {error}");
                    Vec::new()
                },
            )
        });
        Self {
            accepted,
            listed: listed
                .unwrap_or_default()
                .into_iter()
                .map(|(_, key)| key)
                .collect(),
        }
    }

    pub fn accept(&mut self, key: String) {
        self.accepted = Some(key);
    }

    fn judge(&self, key: &PublicKey) -> Verdict {
        let now = describe(key);
        match &self.accepted {
            Some(before) if *before == now => return Verdict::Trusted,
            Some(before) => {
                let before = before.clone();
                return Verdict::Changed { before, now };
            }
            None => {}
        }
        let is_same = |known: &&PublicKey| known.key_data() == key.key_data();
        if self.listed.iter().any(|known| is_same(&known)) {
            return Verdict::Trusted;
        }
        let kind = family(&key.algorithm());
        let mut others = self.listed.iter();
        match others.find(|known| family(&known.algorithm()) == kind) {
            Some(before) => Verdict::Changed {
                before: describe(before),
                now,
            },
            None => Verdict::Unknown(now),
        }
    }

    /// Puts the types of the known keys first. A server has several keys, and
    /// showing another one than before would look like an attack.
    pub fn sort(&self, algorithms: &mut [Algorithm]) {
        let accepted = self.accepted.iter();
        let accepted = accepted.filter_map(|key| key.split(' ').next().map(str::to_owned));
        let listed = self.listed.iter().map(|key| family(&key.algorithm()));
        let known: Vec<_> = accepted.chain(listed).collect();
        algorithms.sort_by_key(|algorithm| !known.contains(&family(algorithm)));
    }
}

/// Watches the connection for the library.
pub struct Watch {
    pub known: Known,
    /// Why the key was refused.
    pub refusal: Arc<Mutex<Option<Verdict>>>,
}

impl client::Handler for Watch {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let verdict = self.known.judge(key);
        let is_trusted = verdict == Verdict::Trusted;
        if !is_trusted {
            let mut refusal = self.refusal.lock().unwrap_or_else(PoisonError::into_inner);
            *refusal = Some(verdict);
        }
        Ok(is_trusted)
    }
}

/// Asks whether to trust a key that is not known yet.
pub fn question(settings: &Settings, verdict: &Verdict) -> Option<(Question, String)> {
    let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
    let address = settings.address();
    let (title, text, detail, key) = match verdict {
        Verdict::Trusted => return None,
        Verdict::Unknown(key) => (
            text("Unknown server", "未知的伺服器"),
            text(
                &format!(
                    "This is the first connection to {address}. Continue only if its administrator confirms this fingerprint:"
                ),
                &format!("這是第一次連線到 {address}。請先向伺服器管理者確認以下指紋，再繼續："),
            ),
            key.clone(),
            key,
        ),
        Verdict::Changed { before, now } => (
            text("The key of the server has changed", "伺服器的金鑰已改變"),
            text(
                &format!(
                    "{address} shows another key than before. Either it was set up again, or somebody is pretending to be this server to read your password and files. Continue only if its administrator confirms the second fingerprint:"
                ),
                &format!(
                    "{address} 出示的金鑰與之前不同。可能是伺服器重新安裝過，也可能是有人冒充它來竊取密碼與檔案。請先向伺服器管理者確認第二個指紋，再繼續："
                ),
            ),
            format!("{before}\n{now}"),
            now,
        ),
    };
    let question = Question {
        title,
        text,
        detail,
        is_risky: true,
        remember: [(TRUSTED_KEY.to_owned(), format!("{address} {key}"))].into(),
        accept: Text::new("Trust and connect").with("zh-TW", "信任並連線"),
        ..Default::default()
    };
    Some((question, key.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{EcdsaCurve, PrivateKey, key::safe_rng};

    fn key(algorithm: Algorithm) -> PublicKey {
        let key = PrivateKey::random(&mut safe_rng(), algorithm).unwrap();
        key.public_key().clone()
    }

    const ECDSA: Algorithm = Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    };

    #[test]
    fn a_key_is_known_only_for_its_server() {
        let settings = Settings::new("files.example", 22);
        let (right, wrong) = (key(Algorithm::Ed25519), key(Algorithm::Ed25519));
        let nothing = Known::new(&settings, "");
        let Verdict::Unknown(description) = nothing.judge(&right) else {
            panic!("should be unknown");
        };
        let (question, accepted) =
            question(&settings, &Verdict::Unknown(description.clone())).unwrap();
        assert_eq!(accepted, description);
        assert!(question.is_risky && question.detail == description);

        let value = &question.remember[TRUSTED_KEY];
        let known = Known::new(&settings, value);
        assert_eq!(known.judge(&right), Verdict::Trusted);
        assert_eq!(
            known.judge(&wrong),
            Verdict::Changed {
                before: description,
                now: describe(&wrong)
            }
        );
        for other in [
            Settings::new("other.example", 22),
            Settings::new("files.example", 2222),
        ] {
            let known = Known::new(&other, value);
            assert!(matches!(known.judge(&right), Verdict::Unknown(_)));
        }
    }

    #[test]
    fn keys_known_to_openssh_are_trusted() {
        let folder = tempfile::tempdir().unwrap();
        let (right, wrong, other) = (key(Algorithm::Ed25519), key(Algorithm::Ed25519), key(ECDSA));
        let line = |host: &str, key: &PublicKey| format!("{host} {}\n", key.to_openssh().unwrap());
        let lines = [
            "# a comment\n".to_owned(),
            line("[files.example]:2222", &right),
            line("elsewhere.example,files.example", &wrong),
        ];
        std::fs::write(folder.path().join("known_hosts"), lines.concat()).unwrap();
        let mut settings = Settings::new("files.example", 2222);
        settings.ssh_folder = Some(folder.path().to_owned());
        let known = Known::new(&settings, "");
        assert_eq!(known.judge(&right), Verdict::Trusted);
        assert!(matches!(known.judge(&wrong), Verdict::Changed { .. }));
        assert!(matches!(known.judge(&other), Verdict::Unknown(_)));
        settings.port = 22;
        let known = Known::new(&settings, "");
        assert_eq!(known.judge(&wrong), Verdict::Trusted);

        // What the user has accepted counts more.
        let mut known = Known::new(&settings, "");
        known.accept(describe(&right));
        assert_eq!(known.judge(&right), Verdict::Trusted);
        assert!(matches!(known.judge(&wrong), Verdict::Changed { .. }));
    }

    #[test]
    fn the_known_type_of_key_is_asked_for() {
        let settings = Settings::new("files.example", 22);
        let mut algorithms = [
            Algorithm::Ed25519,
            ECDSA,
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha512),
            },
            Algorithm::Rsa { hash: None },
        ];
        let before = algorithms.clone();
        Known::new(&settings, "").sort(&mut algorithms);
        assert_eq!(algorithms, before);
        let known = Known::new(&settings, "files.example:22 ssh-rsa SHA256:abc");
        known.sort(&mut algorithms);
        assert_eq!(algorithms[..2], before[2..]);
        assert_eq!(algorithms[2..], before[..2]);
    }
}
