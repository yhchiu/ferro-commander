//! Which servers to believe that they are who they say.

use ferro_vfs::{ErrorKind, VfsError};
use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme, SupportedProtocolVersion,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, ring},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::{
    fmt::Display,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Checks certificates as usual, but accepts one that the user has confirmed.
/// Self-signed certificates are the norm on servers at home and in offices.
#[derive(Debug)]
pub struct Certificates {
    standard: Arc<WebPkiServerVerifier>,
    provider: Arc<CryptoProvider>,
    trusted_fingerprint: String,
    rejected: Mutex<Option<VfsError>>,
}

fn failed(error: &dyn Display) -> VfsError {
    VfsError::other(format!("TLS: {error}"))
}

impl Certificates {
    pub fn new(trusted_fingerprint: &str) -> Result<Arc<Self>, VfsError> {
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
        Ok(Arc::new(Self {
            standard: WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone())
                .build()
                .map_err(|error| failed(&error))?,
            provider,
            trusted_fingerprint: trusted_fingerprint.to_owned(),
            rejected: Mutex::default(),
        }))
    }

    /// Settings for connections that use one of these versions of TLS.
    pub fn config(
        self: &Arc<Self>,
        versions: &[&'static SupportedProtocolVersion],
    ) -> Result<ClientConfig, VfsError> {
        Ok(ClientConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(versions)
            .map_err(|error| failed(&error))?
            .dangerous()
            .with_custom_certificate_verifier(self.clone())
            .with_no_client_auth())
    }

    /// The reason if the last handshake failed because of the certificate. The
    /// fingerprint is in its details, so that the user can confirm it.
    pub fn take_rejection(&self) -> Option<VfsError> {
        self.rejection().take()
    }

    fn rejection(&self) -> MutexGuard<'_, Option<VfsError>> {
        self.rejected.lock().unwrap_or_else(PoisonError::into_inner)
    }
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

impl ServerCertVerifier for Certificates {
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
        *self.rejection() = Some(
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
