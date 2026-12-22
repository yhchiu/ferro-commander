use ferro_plugin::vfs::{ErrorKind, VfsError};
use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, ring},
    pki_types::{CertificateDer, ServerName, UnixTime},
    version::{TLS12, TLS13},
};
use std::sync::{
    Arc, Mutex, PoisonError,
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
    verifier: Arc<Verifier>,
}

impl Tls {
    pub fn new(trusted_fingerprint: &str) -> Result<Self, VfsError> {
        let failed = |error: &dyn std::fmt::Display| VfsError::other(format!("TLS: {error}"));
        #[allow(
            deprecated,
            reason = "ring cross-compiles to Windows with only a C compiler"
        )]
        let provider = Arc::new(ring::default_provider());
        let mut roots = RootCertStore::empty();
        // Certificates installed by the user or company come first; the bundled
        // ones help old systems whose own store is outdated.
        let native = rustls_native_certs::load_native_certs();
        for error in &native.errors {
            log::debug!("system certificates: {error}");
        }
        roots.add_parsable_certificates(native.certs);
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let verifier = Arc::new(Verifier {
            standard: WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone())
                .build()
                .map_err(|error| failed(&error))?,
            provider: provider.clone(),
            trusted_fingerprint: trusted_fingerprint.to_owned(),
            rejected: Mutex::default(),
        });
        let config = |version| -> Result<_, VfsError> {
            Ok(Arc::new(
                ClientConfig::builder_with_provider(provider.clone())
                    .with_protocol_versions(&[version])
                    .map_err(|error| failed(&error))?
                    .dangerous()
                    .with_custom_certificate_verifier(verifier.clone())
                    .with_no_client_auth(),
            ))
        };
        Ok(Self {
            tls12: config(&TLS12)?,
            tls13: config(&TLS13)?,
            needs_tls13: AtomicBool::new(false),
            verifier,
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
        self.verifier
            .rejected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// Checks certificates as usual, but accepts one that the user has confirmed.
/// Self-signed certificates are the norm on home and office FTP servers.
#[derive(Debug)]
struct Verifier {
    standard: Arc<WebPkiServerVerifier>,
    provider: Arc<CryptoProvider>,
    trusted_fingerprint: String,
    rejected: Mutex<Option<VfsError>>,
}

/// SHA-256 in the usual notation, such as `3A:0F:...`.
fn fingerprint(certificate: &CertificateDer<'_>, provider: &CryptoProvider) -> Option<String> {
    let hash = provider.cipher_suites.iter().find_map(|suite| {
        let hash = suite.tls13()?.common.hash_provider;
        (hash.output_len() == 32).then_some(hash)
    })?;
    let digest = hash.hash(certificate);
    Some(
        digest
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let error =
            match self
                .standard
                .verify_server_cert(certificate, intermediates, name, ocsp, now)
            {
                Ok(verified) => return Ok(verified),
                Err(error) => error,
            };
        let fingerprint = fingerprint(certificate, &self.provider).unwrap_or_default();
        if !fingerprint.is_empty() && fingerprint == self.trusted_fingerprint {
            return Ok(ServerCertVerified::assertion());
        }
        *self.rejected.lock().unwrap_or_else(PoisonError::into_inner) = Some(
            VfsError::new(ErrorKind::UntrustedCertificate, error.to_string())
                .with_detail(fingerprint),
        );
        Err(error)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.standard
            .verify_tls12_signature(message, certificate, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.standard
            .verify_tls13_signature(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.standard.supported_verify_schemes()
    }
}
