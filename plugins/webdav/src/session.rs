//! Requests to a server, with what proves who the user is.

use crate::xml::{self, Item};
use digest_auth::{AuthContext, HttpMethod, WwwAuthenticateHeader};
use ferro_net::{base64, certificates::Certificates, proxy};
use ferro_plugin::{
    Field, FieldKind, Question, Text, User, keys,
    vfs::{ErrorKind, Result, VPath, VfsError, names},
};
use reqwest::{
    Client, Method, RequestBuilder, Response, StatusCode, Url,
    header::{
        AUTHORIZATION, COOKIE, HeaderMap, HeaderValue, LOCATION, SET_COOKIE, WWW_AUTHENTICATE,
    },
    redirect::Policy,
};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    error::Error,
    fmt::Write,
    future::Future,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{runtime::Runtime, time::timeout};

/// How long an address may take to answer.
const CONNECT: Duration = Duration::from_secs(10);
/// How long a server may think about a request, or pause within an answer.
const PATIENCE: Duration = Duration::from_secs(60);
/// How often to ask for something that turns out to be wrong.
const TRIES: usize = 3;
const REDIRECTIONS: usize = 5;

pub struct Settings {
    pub user: String,
    pub password: String,
    /// Fingerprint of a certificate the user has confirmed.
    pub trusted_certificate: String,
    /// Address of the proxy server, if there is one.
    pub proxy: String,
}

pub struct Session {
    client: Client,
    /// The folder that is the root for the program. Ends with a slash.
    pub base: Url,
    login: Mutex<Login>,
    cookies: Mutex<Cookies>,
    certificates: Arc<Certificates>,
    // Dropped after everything that needs it.
    runtime: Runtime,
}

struct Login {
    user: String,
    password: String,
    /// The way the server wants it. Unknown until it refuses a request.
    way: Option<Way>,
}

enum Way {
    /// The password as it is.
    Basic,
    /// A number that only somebody with the password can calculate.
    Digest(Box<WwwAuthenticateHeader>),
}

impl Way {
    /// Picks the better way out of those that the server offers.
    fn choose(headers: &HeaderMap) -> Option<Self> {
        let offers = headers.get_all(WWW_AUTHENTICATE).iter();
        let offers: Vec<_> = offers.filter_map(|offer| offer.to_str().ok()).collect();
        let find = |name: &str| {
            offers.iter().find_map(|offer| {
                let start = offer.to_ascii_lowercase().find(name)?;
                Some(&offer[start..])
            })
        };
        let digest = find("digest ").and_then(|offer| digest_auth::parse(offer).ok());
        match digest {
            Some(digest) => Some(Self::Digest(Box::new(digest))),
            None => find("basic").map(|_| Self::Basic),
        }
    }
}

impl Login {
    fn header(&mut self, method: &Method, url: &Url) -> Result<Option<HeaderValue>> {
        let failed =
            |error: &dyn std::fmt::Display| VfsError::new(ErrorKind::AuthFailed, error.to_string());
        let text = match &mut self.way {
            None => return Ok(None),
            Some(Way::Basic) => {
                let secret = format!("{}:{}", self.user, self.password);
                format!("Basic {}", base64(secret.as_bytes()))
            }
            Some(Way::Digest(challenge)) => {
                let method = HttpMethod(Cow::Borrowed(method.as_str()));
                let context = AuthContext::new_with_method(
                    &*self.user,
                    &*self.password,
                    url.path(),
                    None::<&[u8]>,
                    method,
                );
                let answer = challenge.respond(&context);
                answer.map_err(|error| failed(&error))?.to_header_string()
            }
        };
        let mut header = HeaderValue::from_str(&text).map_err(|error| failed(&error))?;
        header.set_sensitive(true);
        Ok(Some(header))
    }
}

/// What the server wants to hear again. Nextcloud checks the password anew with each
/// request otherwise, which takes much longer than most of them.
#[derive(Default)]
struct Cookies(BTreeMap<String, String>);

impl Cookies {
    fn update(&mut self, headers: &HeaderMap) {
        for cookie in headers.get_all(SET_COOKIE) {
            let cookie = cookie.to_str().unwrap_or_default();
            let cookie = cookie.split(';').next().unwrap_or_default();
            let Some((name, value)) = cookie.split_once('=') else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            if matches!(value, "" | "deleted") {
                self.0.remove(name);
            } else {
                self.0.insert(name.to_owned(), value.to_owned());
            }
        }
    }

    fn header(&self) -> Option<HeaderValue> {
        if self.0.is_empty() {
            return None;
        }
        let cookies = self.0.iter().map(|(name, value)| format!("{name}={value}"));
        let text = cookies.collect::<Vec<_>>().join("; ");
        let mut header = HeaderValue::from_str(&text).ok()?;
        header.set_sensitive(true);
        Some(header)
    }
}

/// Writes a path the way it stands in an address.
pub fn encode(path: &str) -> String {
    let mut text = String::with_capacity(path.len());
    for byte in names::encode(path) {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            text.push(byte.into());
        } else {
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

pub fn method(name: &str) -> Method {
    Method::from_bytes(name.as_bytes()).expect("only letters")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// Finds out whether there is a WebDAV server, and what it can do.
    pub fn connect(base: Url, settings: Settings, user: &dyn User) -> Result<(Self, Item)> {
        // Copies run on threads of their own, which wait here for the network.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("webdav")
            .enable_all()
            .build()?;
        let certificates = Certificates::new(&settings.trusted_certificate)?;
        let proxy = proxy::parse(&settings.proxy)?;
        // Nothing but the settings of this program counts.
        let mut client = Client::builder().no_proxy();
        if proxy.is_some() {
            let proxy = reqwest::Proxy::all(&settings.proxy);
            client = client.proxy(proxy.map_err(|error| VfsError::other(error.to_string()))?);
        }
        let client = client
            .tls_backend_preconfigured(certificates.config(rustls::DEFAULT_VERSIONS)?)
            .redirect(Policy::none())
            .connect_timeout(CONNECT)
            // Notices when the other side is gone, however long an upload takes.
            .tcp_keepalive(Duration::from_secs(30))
            .tcp_keepalive_interval(Duration::from_secs(10))
            .tcp_keepalive_retries(3)
            .user_agent("Ferro Commander")
            .build()
            .map_err(|error| VfsError::other(error.to_string()))?;
        let mut session = Self {
            client,
            base,
            login: Mutex::new(Login {
                user: settings.user,
                password: settings.password,
                way: None,
            }),
            cookies: Mutex::default(),
            certificates,
            runtime,
        };
        let greeting = session.greet(user);
        if let (Err(failure), Some(proxy)) = (&greeting, proxy)
            && matches!(
                failure.kind,
                ErrorKind::ConnectionFailed | ErrorKind::Timeout
            )
        {
            // The library does not tell what the proxy server has against it.
            let port = session.base.port_or_known_default().unwrap_or(443);
            let host = session.base.host_str().unwrap_or_default();
            proxy::connect(host, port, Some(&proxy))?;
        }
        Ok((session, greeting?))
    }

    fn greet(&mut self, user: &dyn User) -> Result<Item> {
        let mut questions = 0;
        let mut redirections = 0;
        let mut address = self.base.clone();
        loop {
            let request = self
                .request("PROPFIND", address.clone())
                .header("Depth", "0")
                .body(xml::ABILITIES);
            let response = match self.wait(self.send(request)) {
                Err(failure) if failure.kind == ErrorKind::AuthFailed && questions < TRIES => {
                    self.ask(user, questions > 0)?;
                    questions += 1;
                    continue;
                }
                response => response?,
            };
            if response.status().is_redirection() && redirections < REDIRECTIONS {
                self.base = self.redirected(&response)?;
                address = self.base.clone();
                redirections += 1;
                continue;
            }
            let is_folder = address.path().ends_with('/') && address.path() != "/";
            if response.status() == StatusCode::NOT_FOUND && is_folder {
                // With a slash after its name, a file does not exist.
                address.set_path(self.base.path().trim_end_matches('/'));
                continue;
            }
            if response.status() != StatusCode::MULTI_STATUS {
                return Err(match response.status().as_u16() {
                    200..=299 | 400 | 405 | 501 => VfsError::new(
                        ErrorKind::Unsupported,
                        format!("{} is no WebDAV folder", self.base),
                    ),
                    _ => self.wait(refusal(response)),
                });
            }
            let items = self.wait(self.items(response))?;
            return match items.into_iter().next() {
                Some(item) if item.is_folder => Ok(item),
                _ => Err(ErrorKind::NotADirectory.into()),
            };
        }
    }

    fn ask(&self, user: &dyn User, is_wrong: bool) -> Result<()> {
        let mut login = lock(&self.login);
        let host = self.base.host_str().unwrap_or_default();
        let text = |english: &str, chinese: &str| Text::new(english).with("zh-TW", chinese);
        // A password that was typed into the form is wrong too.
        let is_wrong = is_wrong || !login.password.is_empty();
        let answer = user.ask(&Question {
            title: text(&format!("Log in to {host}"), &format!("登入 {host}")),
            text: if is_wrong {
                text("The server did not accept this.", "伺服器不接受。")
            } else {
                Text::default()
            },
            fields: vec![
                Field::new(keys::USER, text("User", "使用者"), FieldKind::Text)
                    .required()
                    .default_value(&login.user),
                Field::new(
                    keys::PASSWORD,
                    text("Password", "密碼"),
                    FieldKind::Password,
                ),
            ],
            accept: text("Log in", "登入"),
            ..Question::default()
        })?;
        login.user = answer.get(keys::USER).to_owned();
        login.password = answer.get(keys::PASSWORD).to_owned();
        Ok(())
    }

    /// Where the folder is now. The password goes nowhere else than before.
    fn redirected(&self, response: &Response) -> Result<Url> {
        let target = response.headers().get(LOCATION);
        let target = target.and_then(|target| self.base.join(target.to_str().ok()?).ok());
        let Some(mut target) = target else {
            return Err(VfsError::other("the server leads to nowhere"));
        };
        let is_safe = target.scheme() == self.base.scheme() || target.scheme() == "https";
        if target.host_str() != self.base.host_str() || !is_safe {
            return Err(VfsError::other(format!("the server refers to {target}")));
        }
        target.set_query(None);
        if !target.path().ends_with('/') {
            target.set_path(&format!("{}/", target.path()));
        }
        Ok(target)
    }

    pub fn user(&self) -> String {
        lock(&self.login).user.clone()
    }

    /// The address of an item. Folders have a slash at the end.
    pub fn url(&self, path: &VPath, is_folder: bool) -> Url {
        let mut url = self.base.clone();
        let path = encode(path.as_str());
        let slash = if is_folder && !path.ends_with('/') {
            "/"
        } else {
            ""
        };
        url.set_path(&format!(
            "{}{path}{slash}",
            self.base.path().trim_end_matches('/')
        ));
        url
    }

    pub fn request(&self, name: &str, url: Url) -> RequestBuilder {
        self.client.request(method(name), url)
    }

    /// Sends a request whose body can be sent again. Any answer is a success, except
    /// that the user is not who it takes.
    pub async fn send(&self, request: RequestBuilder) -> Result<Response> {
        let again = request.try_clone();
        let response = self.send_once(request, PATIENCE).await?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        // This is the first request, or the way of logging in was only valid for a while.
        let way = Way::choose(response.headers());
        lock(&self.login).way = way;
        lock(&self.cookies).0.clear();
        if let Some(again) = again {
            let response = self.send_once(again, PATIENCE).await?;
            if response.status() != StatusCode::UNAUTHORIZED {
                return Ok(response);
            }
        }
        Err(ErrorKind::AuthFailed.into())
    }

    pub async fn send_once(&self, request: RequestBuilder, patience: Duration) -> Result<Response> {
        let failed = |error| self.explain(error);
        let mut request = request.build().map_err(failed)?;
        let header = lock(&self.login).header(request.method(), request.url())?;
        if let Some(header) = header {
            request.headers_mut().insert(AUTHORIZATION, header);
        }
        if let Some(cookies) = lock(&self.cookies).header() {
            request.headers_mut().insert(COOKIE, cookies);
        }
        let answer = timeout(patience, self.client.execute(request)).await;
        let answer = answer.map_err(|_| ErrorKind::Timeout)?.map_err(failed)?;
        lock(&self.cookies).update(answer.headers());
        Ok(answer)
    }

    /// Reads an answer about items.
    pub async fn items(&self, response: Response) -> Result<Vec<Item>> {
        let text = timeout(PATIENCE, response.text()).await;
        let text = text
            .map_err(|_| ErrorKind::Timeout)?
            .map_err(|error| self.explain(error))?;
        xml::items(&text).map_err(|error| VfsError::other(error.to_string()))
    }

    pub fn explain(&self, error: reqwest::Error) -> VfsError {
        if let Some(rejection) = self.certificates.take_rejection() {
            return rejection;
        }
        let mut kind = if error.is_timeout() {
            ErrorKind::Timeout
        } else if error.is_connect() || error.is_request() || error.is_body() || error.is_decode() {
            ErrorKind::ConnectionFailed
        } else {
            ErrorKind::Other
        };
        // The last one in the chain tells most.
        let mut cause: &dyn Error = &error;
        while let Some(next) = cause.source() {
            cause = next;
            if let Some(error) = cause.downcast_ref::<VfsError>() {
                kind = error.kind;
            } else if let Some(error) = cause.downcast_ref::<io::Error>()
                && error.kind() == io::ErrorKind::TimedOut
            {
                kind = ErrorKind::Timeout;
            }
        }
        VfsError::new(kind, cause.to_string())
    }

    /// Waits for the network.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }

    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        self.runtime.spawn(work)
    }
}

/// Why the server did not do what it was asked for.
pub async fn refusal(response: Response) -> VfsError {
    let status = response.status();
    let text = timeout(PATIENCE, response.text()).await;
    let message = text.ok().and_then(Result::ok);
    let message = message.and_then(|text| xml::message(&text));
    VfsError::new(
        kind_of(status.as_u16()),
        message.unwrap_or_else(|| status.to_string()),
    )
}

pub fn kind_of(status: u16) -> ErrorKind {
    match status {
        401 => ErrorKind::AuthFailed,
        407 => ErrorKind::ConnectionFailed,
        403 => ErrorKind::PermissionDenied,
        404 | 410 => ErrorKind::NotFound,
        // The folder above is missing.
        409 => ErrorKind::NotFound,
        408 | 504 => ErrorKind::Timeout,
        412 => ErrorKind::AlreadyExists,
        414 => ErrorKind::InvalidName,
        413 | 507 => ErrorKind::NoSpace,
        423 => ErrorKind::InUse,
        405 | 501 => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_better_way_is_chosen() {
        let choose = |offers: &[&'static str]| {
            let offers = offers
                .iter()
                .map(|offer| (WWW_AUTHENTICATE, HeaderValue::from_static(offer)));
            match Way::choose(&offers.collect()) {
                Some(Way::Digest(challenge)) => format!("digest {}", challenge.realm),
                Some(Way::Basic) => "basic".into(),
                None => "none".into(),
            }
        };
        let digest = r#"Digest realm="files", nonce="abc", algorithm=MD5, qop="auth""#;
        assert_eq!(choose(&[r#"Basic realm="files""#, digest]), "digest files");
        assert_eq!(choose(&[r#"basic realm="x""#]), "basic");
        assert_eq!(choose(&["Negotiate"]), "none");
        assert_eq!(choose(&[]), "none");
    }

    #[test]
    fn cookies_are_kept_until_they_are_taken_back() {
        let mut cookies = Cookies::default();
        let mut answer = |lines: &[&'static str]| {
            let lines = lines.iter().map(|line| HeaderValue::from_static(line));
            cookies.update(&lines.map(|line| (SET_COOKIE, line)).collect());
            let header = cookies.header();
            header.map(|header| header.to_str().unwrap().to_owned())
        };
        assert_eq!(answer(&[]), None);
        let first = answer(&["b=2=3; Path=/; HttpOnly", " a = 1 ", "nonsense"]);
        assert_eq!(first.as_deref(), Some("a=1; b=2=3"));
        assert_eq!(answer(&["b=4"]).as_deref(), Some("a=1; b=4"));
        assert_eq!(answer(&["a=deleted; Max-Age=0"]).as_deref(), Some("b=4"));
        assert_eq!(answer(&["b=; Max-Age=0"]), None);
    }

    #[test]
    fn names_are_made_safe_for_addresses() {
        assert_eq!(encode("/a b/100%#?.txt"), "/a%20b/100%25%23%3F.txt");
        assert_eq!(encode("中"), "%E4%B8%AD");
    }
}
