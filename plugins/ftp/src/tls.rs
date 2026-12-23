use ferro_net::certificates::Certificates;
use ferro_plugin::vfs::VfsError;
use rustls::{
    ClientConfig,
    version::{TLS12, TLS13},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

/// TLS settings shared by all connections of a session. Sharing them lets data
/// connections resume the TLS session of the control connection, which many
/// servers insist on.
///
/// The tickets that TLS 1.3 uses for this work only once, and new ones arrive on
/// data the client reads, which there is none of in an upload. After a few
/// uploads the client would run out. The sessions of TLS 1.2 can be resumed any
/// number of times, so that version is preferred, and 1.3 is used with servers
/// that know nothing else.
pub struct Tls {
    tls12: Arc<ClientConfig>,
    tls13: Arc<ClientConfig>,
    needs_tls13: AtomicBool,
    certificates: Arc<Certificates>,
}

impl Tls {
    pub fn new(trusted_fingerprint: &str) -> Result<Self, VfsError> {
        let certificates = Certificates::new(trusted_fingerprint)?;
        Ok(Self {
            tls12: certificates.config(&[&TLS12])?.into(),
            tls13: certificates.config(&[&TLS13])?.into(),
            needs_tls13: AtomicBool::new(false),
            certificates,
        })
    }

    pub fn config(&self) -> Arc<ClientConfig> {
        let version = if self.needs_tls13.load(Relaxed) {
            &self.tls13
        } else {
            &self.tls12
        };
        version.clone()
    }

    /// Looks at the error of a failed connection. Returns true if the server
    /// wants the other TLS version, which is then used from now on.
    pub fn switch_version(&self, error: &std::io::Error) -> bool {
        use rustls::{AlertDescription::*, Error::AlertReceived};
        let inner = error.get_ref().and_then(|inner| inner.downcast_ref());
        matches!(
            inner,
            Some(AlertReceived(ProtocolVersion | HandshakeFailure))
        ) && !self.needs_tls13.swap(true, Relaxed)
    }

    /// The reason if the last handshake failed because of the certificate.
    pub fn take_rejection(&self) -> Option<VfsError> {
        self.certificates.take_rejection()
    }
}
