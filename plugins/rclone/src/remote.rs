//! Gives orders to a running rclone. See <https://rclone.org/rc/>.

use crate::program::{Program, USER};
use ferro_net::http::{Http, PATIENCE};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use reqwest::{Method, RequestBuilder, Response, StatusCode, Url, header::RANGE};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc, time::Duration};

/// The account in the settings of rclone, which are only in its memory.
pub const ACCOUNT: &str = "cloud:";

/// How long most orders may take. rclone tries again by itself when a service is busy,
/// and gives up on one that does not answer.
const LONG: Duration = Duration::from_secs(5 * 60);
/// For those that take as long as there is something to do.
pub const ENDLESS: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// An rclone that runs for one connection.
pub struct Remote {
    pub http: Arc<Http>,
    pub address: Url,
    program: Program,
}

#[derive(Deserialize)]
struct Complaint {
    // What was asked comes with it, which can be secret.
    error: String,
}

impl Remote {
    /// `proxy` is the address of the proxy server, and may be empty.
    pub fn start(program: &Path, proxy: &str) -> Result<Self> {
        let program = Program::start(program, proxy)?;
        let address = Url::parse(&program.address);
        let address =
            address.map_err(|error| VfsError::other(format!("{}: {error}", program.address)))?;
        Ok(Self {
            http: Arc::new(Http::new("rclone", "", "")?),
            address,
            program,
        })
    }

    fn request(&self, method: Method, place: &str) -> RequestBuilder {
        let mut address = self.address.clone();
        address.set_path(place);
        let request = self.http.request(method, address);
        request.basic_auth(USER, Some(&self.program.password))
    }

    /// Carries out an order, and returns the answer.
    pub async fn order(&self, order: &str, details: Value) -> Result<Value> {
        self.order_within(order, details, LONG).await
    }

    pub async fn order_within(
        &self,
        order: &str,
        details: Value,
        patience: Duration,
    ) -> Result<Value> {
        let request = self.request(Method::POST, order);
        let request = request
            .header("Content-Type", "application/json")
            .body(details.to_string())
            .build()
            .map_err(|error| self.http.explain(error))?;
        let response = self.http.send(request, patience).await?;
        if response.status() != StatusCode::OK {
            return Err(self.refusal(response).await);
        }
        let text = self.http.text_within(response, LONG).await?;
        serde_json::from_str(&text)
            .map_err(|error| VfsError::other(format!("rclone answers nonsense: {error}")))
    }

    /// Asks for a file of the account. `Err` has the reason if the service does not want
    /// to hand it out.
    pub async fn file(&self, method: Method, place: &str, offset: u64) -> Result<Response> {
        let place = format!("/[{ACCOUNT}]/{}", escape(place));
        let mut request = self.request(method, &place);
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let request = request.build().map_err(|error| self.http.explain(error))?;
        self.http.send(request, LONG).await
    }

    /// Why something did not work.
    pub async fn refusal(&self, response: Response) -> VfsError {
        let status = response.status();
        let text = self.http.text_within(response, PATIENCE).await;
        let text = text.unwrap_or_default();
        match serde_json::from_str::<Complaint>(&text) {
            Ok(complaint) => reason(&complaint.error),
            Err(_) => VfsError::other(format!("rclone answers {status}")),
        }
    }

    /// Sets up the account. `parameters` are those of rclone for a service.
    pub async fn set_up(
        &self,
        service: &str,
        parameters: &Map<String, Value>,
        options: Value,
    ) -> Result<Value> {
        let order = json!({
            "name": ACCOUNT.trim_end_matches(':'),
            "type": service,
            "parameters": parameters,
            "opt": options,
        });
        self.order_within("config/create", order, ENDLESS).await
    }

    /// The settings of the account, with tokens that may have been replaced since.
    pub async fn settings(&self) -> Result<Map<String, Value>> {
        let order = json!({ "name": ACCOUNT.trim_end_matches(':') });
        match self.order("config/get", order).await? {
            Value::Object(settings) => Ok(settings),
            other => Err(VfsError::other(format!("no settings: {other}"))),
        }
    }
}

/// A path as it is written in an address. `%` is left for the last step, which does not
/// know that it means itself here.
fn escape(place: &str) -> String {
    let mut text = String::new();
    for byte in place.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                text.push(byte.into());
            }
            _ => text.push_str(&format!("%{byte:02X}")),
        }
    }
    text
}

/// Finds out what an explanation of rclone, or of a service, means. There is nothing but
/// text: the status of the answer is mostly 500.
pub fn reason(text: &str) -> VfsError {
    let has = |parts: &[&str]| parts.iter().any(|part| text.contains(part));
    let kind = if has(&[
        "object not found",
        "directory not found",
        "no such file or directory",
        "cannot find the file",
    ]) {
        ErrorKind::NotFound
    } else if has(&["file already exist"]) {
        ErrorKind::AlreadyExists
    } else if has(&["is a directory not a file"]) {
        ErrorKind::IsADirectory
    } else if has(&["is a file not a directory"]) {
        ErrorKind::NotADirectory
    } else if has(&["directory not empty", "not empty"]) {
        ErrorKind::NotEmpty
    } else if has(&["i/o timeout", "deadline exceeded", "Client.Timeout"]) {
        ErrorKind::Timeout
    } else if has(&[
        "dial tcp",
        "no such host",
        "connection reset",
        "proxyconnect",
    ]) {
        ErrorKind::ConnectionFailed
    } else if has(&[
        "config reconnect",
        "invalid_grant",
        "invalid_client",
        "unauthorized_client",
        "expired_access_token",
        "invalid_access_token",
        "deleted_client",
        "access_denied",
        "InvalidAuthenticationToken",
    ]) {
        ErrorKind::AuthFailed
    } else if has(&[
        "storageQuotaExceeded",
        "insufficient_space",
        "quotaLimitReached",
        "no space left",
    ]) {
        ErrorKind::NoSpace
    } else if has(&[
        "insufficientFilePermissions",
        "accessDenied",
        "no_permission",
        "permission denied",
    ]) {
        ErrorKind::PermissionDenied
    } else {
        ErrorKind::Other
    };
    VfsError::new(kind, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explanations_are_understood() {
        for (text, kind) in [
            ("directory not found", ErrorKind::NotFound),
            (
                "error in ListJSON: directory not found",
                ErrorKind::NotFound,
            ),
            (
                "CopyURL failed: file already exist",
                ErrorKind::AlreadyExists,
            ),
            ("rmdir failed: directory not empty", ErrorKind::NotEmpty),
            (
                "couldn't list directory: Get \"https://files.example\": dial tcp: lookup \
                 files.example: no such host",
                ErrorKind::ConnectionFailed,
            ),
            (
                "Get \"https://files.example\": dial tcp 192.0.2.1:443: i/o timeout",
                ErrorKind::Timeout,
            ),
            (
                "couldn't fetch token: invalid_grant: maybe token expired? - try refreshing \
                 with \"rclone config reconnect cloud:\"",
                ErrorKind::AuthFailed,
            ),
            // The network is to blame, not the token.
            (
                "couldn't fetch token: Post \"https://login.example/token\": dial tcp: lookup \
                 login.example: no such host",
                ErrorKind::ConnectionFailed,
            ),
            (
                "googleapi: Error 403: The user's Drive storage quota has been exceeded., \
                 storageQuotaExceeded",
                ErrorKind::NoSpace,
            ),
            ("something else", ErrorKind::Other),
        ] {
            let error = reason(text);
            assert_eq!((error.kind, &*error.message), (kind, text));
        }
    }

    #[test]
    fn paths_are_written_for_addresses() {
        assert_eq!(escape("a b/c%20#?.txt"), "a%20b/c%2520%23%3F.txt");
        assert_eq!(escape("中/~[1]"), "%E4%B8%AD/~%5B1%5D");
        let mut address = Url::parse("http://127.0.0.1:1/").unwrap();
        address.set_path(&format!("/[cloud:]/{}", escape("100%/a?b#c")));
        let expected = "http://127.0.0.1:1/[cloud:]/100%25/a%3Fb%23c";
        assert_eq!(address.as_str(), expected);
    }
}
