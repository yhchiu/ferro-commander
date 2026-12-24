//! One logged-in connection to a server.

use crate::{encoding::NameEncoding, listing::with_mode, tls::Tls};
use ferro_net::proxy::{self, Proxy};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use std::{collections::HashSet, net::TcpStream, time::Duration};
use suppaftp::{
    FtpError, FtpResult, Mode, RustlsConnector, RustlsFtpStream, Status, types::FileType,
};

/// Generous, because servers go quiet while they finish storing a large file.
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    None,
    /// Use TLS if the server has it.
    Opportunistic,
    Explicit,
    Implicit,
}

#[derive(Clone)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub security: Security,
    pub encoding: NameEncoding,
    pub active: bool,
    pub trusted_certificate: String,
    pub proxy: Option<Proxy>,
}

pub struct Connection {
    pub ftp: RustlsFtpStream,
    features: HashSet<String>,
    pub encrypted: bool,
}

impl Connection {
    pub fn open(settings: &Settings, tls: &Tls) -> Result<Self> {
        let _ = tls.take_rejection();
        let mut secured = Self::connect(settings, tls);
        if let Err(FtpError::ConnectionError(error)) = &secured
            && tls.switch_version(error)
        {
            secured = Self::connect(settings, tls);
        }
        let (ftp, encrypted) =
            secured.map_err(|failure| tls.take_rejection().unwrap_or_else(|| error(failure)))?;
        Self::log_in(ftp, encrypted, settings)
    }

    /// Connects and starts TLS. Also returns whether TLS is in use.
    fn connect(settings: &Settings, tls: &Tls) -> FtpResult<(RustlsFtpStream, bool)> {
        let connector = || RustlsConnector::from(tls.config());
        let host = &settings.host;
        let greet = || RustlsFtpStream::connect_with_stream(dial(settings)?);
        match settings.security {
            Security::None => Ok((greet()?, false)),
            Security::Implicit => {
                let mut ftp = RustlsFtpStream::connect_secure_implicit_with_stream(
                    dial(settings)?,
                    connector(),
                    host,
                )?;
                // The library encrypts data connections from now on, but does
                // not tell the server.
                for command in ["PBSZ 0", "PROT P"] {
                    ftp.custom_command(command, &[Status::CommandOk])?;
                }
                Ok((ftp, true))
            }
            Security::Explicit => Ok((greet()?.into_secure(connector(), host)?, true)),
            Security::Opportunistic => match greet()?.into_secure(connector(), host) {
                Ok(ftp) => Ok((ftp, true)),
                // Only a server that refuses the command itself gets an
                // unencrypted connection. A failed handshake may be an attack,
                // so that stays an error.
                Err(FtpError::UnexpectedResponse(_)) => {
                    log::warn!("{host} does not offer TLS, the connection is not encrypted");
                    Ok((greet()?, false))
                }
                Err(other) => Err(other),
            },
        }
    }

    fn log_in(mut ftp: RustlsFtpStream, encrypted: bool, settings: &Settings) -> Result<Self> {
        ftp.set_encoding(settings.encoding);
        let peer = ftp.get_ref().peer_addr()?;
        if settings.active && settings.proxy.is_some() {
            log::warn!("servers cannot connect to this computer through a proxy server");
        }
        ftp.set_mode(match (settings.active, peer.is_ipv6()) {
            _ if settings.proxy.is_some() => Mode::Passive,
            (true, _) => Mode::Active,
            (false, true) => Mode::ExtendedPassive,
            (false, false) => Mode::Passive,
        });
        // Use the address we already talk to instead of the one the server
        // claims, which is wrong behind many routers.
        ftp.set_passive_nat_workaround(true);
        let (host, proxy) = (settings.host.clone(), settings.proxy.clone());
        let mut ftp = ftp.passive_stream_builder(move |address| match &proxy {
            // The address is that of the proxy server, the port that of the server.
            Some(proxy) => connect(&host, address.port(), Some(proxy)),
            None => connect(&address.ip().to_string(), address.port(), None),
        });

        ftp.login(settings.user.as_str(), settings.password.as_str())
            .map_err(|failure| match failure {
                FtpError::UnexpectedResponse(response) if response.status.code() != 421 => {
                    VfsError::new(ErrorKind::AuthFailed, text(&response))
                }
                other => error(other),
            })?;
        // Works with all addresses, but which kind the server has remains unknown.
        let extended = &[Status::ExtendedPassiveMode];
        if settings.proxy.is_some() && ftp.custom_command("EPSV", extended).is_ok() {
            ftp.set_mode(Mode::ExtendedPassive);
        }
        ftp.transfer_type(FileType::Binary).map_err(error)?;
        let features = ftp.feat().unwrap_or_default();
        let facts = features
            .iter()
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("MLST"));
        if let Some(facts) = facts.and_then(|(_, facts)| with_mode(facts.as_deref()?)) {
            let _ = ftp.opts("MLST", Some(facts));
        }
        let features: HashSet<String> = features
            .into_keys()
            .map(|name| name.trim().to_ascii_uppercase())
            .collect();
        if settings.encoding == NameEncoding::Utf8 && features.contains("UTF8") {
            let _ = ftp.opts("UTF8", Some("ON"));
        }
        Ok(Self {
            ftp,
            features,
            encrypted,
        })
    }

    pub fn supports(&self, feature: &str) -> bool {
        self.features.contains(feature)
    }

    /// Whether the server still answers.
    pub fn is_alive(&mut self) -> bool {
        self.ftp.noop().is_ok()
    }

    /// Closes the socket at once. Used to abandon a transfer: `ABOR` is answered
    /// differently, late or not at all depending on the server.
    pub fn kill(&self) {
        let _ = self.ftp.get_ref().shutdown(std::net::Shutdown::Both);
    }
}

fn dial(settings: &Settings) -> FtpResult<TcpStream> {
    connect(&settings.host, settings.port, settings.proxy.as_ref())
}

fn connect(host: &str, port: u16, proxy: Option<&Proxy>) -> FtpResult<TcpStream> {
    let failed = FtpError::ConnectionError;
    let stream = proxy::connect(host, port, proxy).map_err(|error| failed(error.into()))?;
    let time = Some(REPLY_TIMEOUT);
    stream.set_read_timeout(time).map_err(failed)?;
    stream.set_write_timeout(time).map_err(failed)?;
    Ok(stream)
}

/// The words of the server without the status code.
fn text(response: &suppaftp::types::Response) -> String {
    let body = String::from_utf8_lossy(&response.body);
    let body = body.trim();
    let is_code = |code: &str| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_digit());
    match body.split_once([' ', '-']) {
        Some((code, rest)) if is_code(code) => rest.trim().to_owned(),
        _ => body.to_owned(),
    }
}

/// Classifies an error. Servers use code 550 for almost everything, so the
/// words are the only hint.
pub fn error(error: FtpError) -> VfsError {
    match error {
        FtpError::ConnectionError(io) => {
            let mut error = VfsError::from(io);
            if error.kind == ErrorKind::Other {
                error.kind = ErrorKind::ConnectionFailed;
            }
            error
        }
        FtpError::UnexpectedResponse(response) => {
            let text = text(&response);
            let lower = text.to_ascii_lowercase();
            let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
            let kind = match response.status.code() {
                421 | 425 | 426 => ErrorKind::ConnectionFailed,
                452 | 552 => ErrorKind::NoSpace,
                530 | 532 => ErrorKind::AuthFailed,
                500 | 502 | 504 => ErrorKind::Unsupported,
                _ if says(&["not empty"]) => ErrorKind::NotEmpty,
                _ if says(&["no such", "not found", "cannot find", "not exist"]) => {
                    ErrorKind::NotFound
                }
                _ if says(&["exists"]) => ErrorKind::AlreadyExists,
                _ if says(&["denied", "permission", "not permitted", "not allowed"]) => {
                    ErrorKind::PermissionDenied
                }
                553 => ErrorKind::PermissionDenied,
                _ => ErrorKind::Other,
            };
            VfsError::new(kind, text)
        }
        other => VfsError::other(other.to_string()),
    }
}
