//! Logging in to services that do not take passwords from programs. The user does it on
//! their page, in the browser (OAuth 2.0 with PKCE: RFC 6749, 7636 and 8252).

use crate::{
    browser::{self, Browser, WayBack, for_address, random_letters},
    http::{Http, PATIENCE},
};
use ferro_vfs::{ErrorKind, Result, VfsError};
use reqwest::{Method, Url, header::CONTENT_TYPE};
use ring::digest::{SHA256, digest};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// Tokens are replaced this long before they expire.
const MARGIN: Duration = Duration::from_secs(60);

/// What there is to know about a service. The numbers come from the registration of this
/// program there.
#[derive(Debug, Clone)]
pub struct Service {
    /// The page where the user logs in.
    pub page: String,
    /// Where the program gets tokens.
    pub tokens: String,
    pub client: String,
    /// Some services give one to every program, although it cannot be a secret there. May
    /// be empty.
    pub client_secret: String,
    pub way_back: WayBack,
    /// Further parameters for the page, such as `scope`.
    pub parameters: Vec<(&'static str, String)>,
}

/// Opens a page, and waits until the function returns true.
pub type Browse<'a> = &'a mut dyn FnMut(&str, &mut dyn FnMut() -> bool) -> Result<()>;
/// Keeps the token with which the program can log in again without the user.
pub type Keep = Box<dyn Fn(&str) + Send + Sync>;

/// A login that stays valid, as long as the service wants that.
pub struct Login {
    http: Arc<Http>,
    service: Service,
    keep: Keep,
    tokens: Mutex<Tokens>,
}

#[derive(Default)]
struct Tokens {
    /// For requests.
    access: String,
    /// When to replace it, if that is known.
    until: Option<Instant>,
    /// For the next pair. Empty if there is none.
    refresh: String,
}

impl Tokens {
    fn is_fresh(&self) -> bool {
        !self.access.is_empty() && self.until.is_none_or(|until| Instant::now() < until)
    }
}

impl Login {
    /// Uses what was kept the last time, or lets the user log in if that is empty or the
    /// service does not take it anymore.
    pub fn new(
        http: Arc<Http>,
        service: Service,
        kept: &str,
        keep: Keep,
        browse: Browse,
    ) -> Result<Arc<Self>> {
        let mut login = Self {
            http: http.clone(),
            service,
            keep,
            tokens: Mutex::default(),
        };
        login.tokens.get_mut().refresh = kept.to_owned();
        let mut is_known = false;
        if !kept.is_empty() {
            let tokens = login.tokens.get_mut();
            let mut tokens = std::mem::take(tokens);
            match http.wait(login.refresh(&mut tokens)) {
                Ok(()) => is_known = true,
                Err(error) if error.kind == ErrorKind::AuthFailed => {
                    log::info!("the login has to be renewed: {error}");
                }
                Err(error) => return Err(error),
            }
            *login.tokens.get_mut() = tokens;
        }
        if !is_known {
            let tokens = login.log_in(browse)?;
            *login.tokens.get_mut() = tokens;
        }
        Ok(Arc::new(login))
    }

    fn log_in(&self, browse: Browse) -> Result<Tokens> {
        let mut browser = Browser::new(self.service.way_back)?;
        let verifier = random_letters()?;
        let challenge = for_address(digest(&SHA256, verifier.as_bytes()).as_ref());
        let mut page = Url::parse(&self.service.page).map_err(wrong_address)?;
        page.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.service.client)
            .append_pair("redirect_uri", browser.address())
            .append_pair("state", browser.state())
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .extend_pairs(&self.service.parameters);
        let mut found = None;
        browse(page.as_str(), &mut || {
            found = found.take().or_else(|| browser.poll());
            found.is_some()
        })?;
        let found = found.ok_or(ErrorKind::Cancelled)?;
        if let Some(refusal) = browser::refusal(&found) {
            return Err(refusal);
        }
        let code = found.get("code").map_or("", String::as_str);
        let mut tokens = Tokens::default();
        self.http.wait(self.fetch(
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", browser.address()),
                ("code_verifier", &verifier),
            ],
            &mut tokens,
        ))?;
        Ok(tokens)
    }

    async fn refresh(&self, tokens: &mut Tokens) -> Result<()> {
        let old = tokens.refresh.clone();
        if old.is_empty() {
            let error = "the login has expired";
            return Err(VfsError::new(ErrorKind::AuthFailed, error));
        }
        let parameters = [("grant_type", "refresh_token"), ("refresh_token", &old)];
        self.fetch(&parameters, tokens).await
    }

    /// Asks the service for tokens.
    async fn fetch(&self, parameters: &[(&str, &str)], tokens: &mut Tokens) -> Result<()> {
        let service = &self.service;
        let url = Url::parse(&service.tokens).map_err(wrong_address)?;
        // A form looks like the end of an address.
        let mut form = url.clone();
        form.set_query(None);
        {
            let mut form = form.query_pairs_mut();
            form.extend_pairs(parameters);
            form.append_pair("client_id", &service.client);
            if !service.client_secret.is_empty() {
                form.append_pair("client_secret", &service.client_secret);
            }
        }
        let request = self.http.request(Method::POST, url);
        let request = request
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form.query().unwrap_or_default().to_owned())
            .build();
        let request = request.map_err(|error| self.http.explain(error))?;
        let response = self.http.send(request, PATIENCE).await?;
        let status = response.status();
        let text = self.http.text(response).await?;
        let answer: Value = serde_json::from_str(&text).unwrap_or_default();
        let access = answer["access_token"].as_str().unwrap_or_default();
        if !status.is_success() || access.is_empty() {
            return Err(refusal(&answer, status.as_str()));
        }
        tokens.access = access.to_owned();
        tokens.until =
            seconds(&answer["expires_in"]).map(|time| Instant::now() + time - MARGIN.min(time / 2));
        let refresh = answer["refresh_token"].as_str().unwrap_or_default();
        if !refresh.is_empty() && refresh != tokens.refresh {
            tokens.refresh = refresh.to_owned();
            // The keyring may ask the user for permission.
            tokio::task::block_in_place(|| (self.keep)(refresh));
        }
        Ok(())
    }

    /// The token for the next request.
    pub async fn token(self: &Arc<Self>) -> Result<String> {
        self.renew("").await
    }

    /// The token for another try after the service has refused one, although it should
    /// still have been good.
    pub async fn renew(self: &Arc<Self>, refused: &str) -> Result<String> {
        let (login, refused) = (self.clone(), refused.to_owned());
        // Once the service has sent a new pair, the old one may be worthless. So this
        // ends well even if nobody waits for it anymore.
        let work = self.http.spawn(async move {
            let mut tokens = login.tokens.lock().await;
            if !tokens.is_fresh() || tokens.access == refused {
                login.refresh(&mut tokens).await?;
            }
            Ok(tokens.access.clone())
        });
        work.await
            .unwrap_or_else(|_| Err(ErrorKind::ConnectionFailed.into()))
    }
}

fn wrong_address(error: impl std::fmt::Display) -> VfsError {
    VfsError::other(format!("wrong address of the service: {error}"))
}

/// Some services write numbers as text.
fn seconds(value: &Value) -> Option<Duration> {
    let number = value.as_u64().or_else(|| value.as_str()?.parse().ok());
    // More than a year would be too much for some clocks.
    number.map(|seconds| Duration::from_secs(seconds.min(366 * 24 * 60 * 60)))
}

/// Why there are no tokens. Those that the user can do something about by logging in
/// again are [`ErrorKind::AuthFailed`].
fn refusal(answer: &Value, status: &str) -> VfsError {
    let error = answer["error"].as_str().unwrap_or_default();
    let about = answer["error_description"].as_str().unwrap_or(error);
    let kind = match error {
        "invalid_grant" | "interaction_required" | "login_required" | "consent_required" => {
            ErrorKind::AuthFailed
        }
        _ => ErrorKind::Other,
    };
    let message = if about.is_empty() {
        format!("the service refused the login: {status}")
    } else {
        about.to_owned()
    };
    VfsError::new(kind, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Parameters;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::Mutex as StdMutex,
        thread,
    };

    /// A service that knows one code and one token at a time.
    #[derive(Default)]
    struct State {
        /// What the page got, which the code belongs to.
        page: Parameters,
        /// The token that it takes the next time.
        refresh: String,
        /// How long tokens are good, in seconds.
        lifetime: u32,
        /// Requests for tokens so far.
        requests: Vec<Parameters>,
    }

    struct Fake {
        state: Arc<StdMutex<State>>,
        port: u16,
    }

    fn parameters(text: &str) -> Parameters {
        let url = Url::parse(&format!("http://here/?{text}")).unwrap();
        url.query_pairs().into_owned().collect()
    }

    impl State {
        fn answer(&mut self, form: Parameters) -> (u16, String) {
            let number = self.requests.len();
            let is_right = match form["grant_type"].as_str() {
                "authorization_code" => {
                    let verifier = digest(&SHA256, form["code_verifier"].as_bytes());
                    form["code"] == "the code"
                        && form["redirect_uri"] == self.page["redirect_uri"]
                        && for_address(verifier.as_ref()) == self.page["code_challenge"]
                }
                "refresh_token" => form["refresh_token"] == self.refresh,
                _ => false,
            };
            assert_eq!(form["client_id"], "this program");
            assert_eq!(form["client_secret"], "not a secret & such");
            self.requests.push(form);
            if !is_right {
                let error = r#"{"error":"invalid_grant","error_description":"Too old"}"#;
                return (400, error.to_owned());
            }
            self.refresh = format!("refresh {number}");
            let tokens = format!(
                r#"{{"access_token":"access {number}","expires_in":{},"refresh_token":"{}"}}"#,
                self.lifetime, self.refresh
            );
            (200, tokens)
        }
    }

    impl Fake {
        fn new(lifetime: u32) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let state = Arc::new(StdMutex::new(State {
                lifetime,
                ..State::default()
            }));
            let shared = state.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let mut stream = BufReader::new(stream.unwrap());
                    let mut len = 0;
                    loop {
                        let mut line = String::new();
                        stream.read_line(&mut line).unwrap();
                        let line = line.trim_end().to_ascii_lowercase();
                        if let Some(value) = line.strip_prefix("content-length: ") {
                            len = value.parse().unwrap();
                        }
                        if line.is_empty() {
                            break;
                        }
                    }
                    let mut form = vec![0; len];
                    stream.read_exact(&mut form).unwrap();
                    let form = parameters(str::from_utf8(&form).unwrap());
                    let (status, text) = shared.lock().unwrap().answer(form);
                    write!(
                        stream.get_mut(),
                        "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    )
                    .unwrap();
                }
            });
            Self { state, port }
        }

        fn service(&self) -> Service {
            Service {
                page: "https://login.example/page?theme=dark".into(),
                tokens: format!("http://127.0.0.1:{}/tokens", self.port),
                client: "this program".into(),
                client_secret: "not a secret & such".into(),
                way_back: WayBack {
                    host: "127.0.0.1",
                    port: 0,
                    path: "/",
                },
                parameters: vec![("scope", "all files".into())],
            }
        }

        /// How many requests for tokens there were.
        fn requests(&self) -> usize {
            self.state.lock().unwrap().requests.len()
        }

        /// Plays the user and the browser. `bring` turns the right state into what the
        /// browser brings back, one visit after the other.
        fn browse(
            &self,
            address: &str,
            is_done: &mut dyn FnMut() -> bool,
            bring: &[&dyn Fn(&str) -> String],
        ) -> Result<()> {
            let page = Url::parse(address).unwrap();
            assert_eq!(page.host_str(), Some("login.example"));
            let page: Parameters = page.query_pairs().into_owned().collect();
            assert_eq!(page["theme"], "dark");
            assert_eq!(page["scope"], "all files");
            assert_eq!(page["code_challenge_method"], "S256");
            let back = Url::parse(&page["redirect_uri"]).unwrap();
            let state = page["state"].clone();
            self.state.lock().unwrap().page = page;
            for bring in bring {
                assert!(!is_done());
                let mut stream = TcpStream::connect(("127.0.0.1", back.port().unwrap())).unwrap();
                write!(stream, "GET /?{} HTTP/1.1\r\n\r\n", bring(&state)).unwrap();
                for _ in 0..50 {
                    if is_done() {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
            // Nobody wants to wait forever.
            Err(ErrorKind::Cancelled.into())
        }
    }

    /// A login, and the tokens that it wants to keep.
    fn log_in(
        fake: &Fake,
        kept: &str,
        bring: &[&dyn Fn(&str) -> String],
    ) -> (Result<Arc<Login>>, Arc<StdMutex<Vec<String>>>) {
        let http = Arc::new(Http::new("login", "", "").unwrap());
        let list = Arc::<StdMutex<Vec<String>>>::default();
        let shared = list.clone();
        let keep = Box::new(move |token: &str| shared.lock().unwrap().push(token.into()));
        let login = Login::new(http, fake.service(), kept, keep, &mut |address, is_done| {
            fake.browse(address, is_done, bring)
        });
        (login, list)
    }

    fn right(state: &str) -> String {
        format!("code=the+code&state={state}")
    }

    fn token(login: &Arc<Login>) -> Result<String> {
        login.http.wait(login.token())
    }

    #[test]
    fn the_user_logs_in_with_the_browser() {
        let fake = Fake::new(3600);
        // Somebody else tries as well.
        let wrong = |_: &str| "code=other&state=other".to_owned();
        let (login, kept) = log_in(&fake, "", &[&wrong, &right]);
        let login = login.unwrap();
        assert_eq!(*kept.lock().unwrap(), ["refresh 0"]);
        for _ in 0..2 {
            assert_eq!(token(&login).unwrap(), "access 0");
        }
        assert_eq!(fake.requests(), 1);
    }

    #[test]
    fn nothing_is_kept_without_a_login() {
        let fake = Fake::new(3600);
        let wrong = |_: &str| "code=the+code&state=other".to_owned();
        let (login, kept) = log_in(&fake, "", &[&wrong]);
        assert_eq!(login.err().unwrap().kind, ErrorKind::Cancelled);
        let refuse = |state: &str| format!("error=access_denied&state={state}");
        let (login, _) = log_in(&fake, "", &[&refuse]);
        assert_eq!(login.err().unwrap().kind, ErrorKind::Cancelled);
        assert_eq!(fake.requests(), 0);
        let old = |state: &str| format!("code=older&state={state}");
        let (login, _) = log_in(&fake, "", &[&old]);
        let error = login.err().unwrap();
        assert_eq!(
            (error.kind, &*error.message),
            (ErrorKind::AuthFailed, "Too old")
        );
        assert!(kept.lock().unwrap().is_empty());
    }

    #[test]
    fn the_browser_is_needed_only_once() {
        let fake = Fake::new(3600);
        fake.state.lock().unwrap().refresh = "kept".into();
        let (login, kept) = log_in(&fake, "kept", &[]);
        assert_eq!(token(&login.unwrap()).unwrap(), "access 0");
        assert_eq!(*kept.lock().unwrap(), ["refresh 0"]);
        // The same one again is too old.
        let (login, kept) = log_in(&fake, "kept", &[&right]);
        assert_eq!(token(&login.unwrap()).unwrap(), "access 2");
        assert_eq!(*kept.lock().unwrap(), ["refresh 2"]);
        // Without an answer nobody knows whether it is.
        let mut service = fake.service();
        service.tokens = "http://127.0.0.1:1/".into();
        let http = Arc::new(Http::new("login", "", "").unwrap());
        let login = Login::new(http, service, "refresh 2", Box::new(|_| {}), &mut |_, _| {
            panic!("the browser is not needed")
        });
        assert_eq!(login.err().unwrap().kind, ErrorKind::ConnectionFailed);
    }

    #[test]
    fn expired_tokens_are_replaced_once() {
        let fake = Fake::new(1);
        let (login, kept) = log_in(&fake, "", &[&right]);
        let login = login.unwrap();
        assert_eq!(token(&login).unwrap(), "access 0");
        thread::sleep(Duration::from_millis(600));
        fake.state.lock().unwrap().lifetime = 3600;
        let all: Vec<_> = (0..8)
            .map(|_| {
                let login = login.clone();
                thread::spawn(move || token(&login).unwrap())
            })
            .collect();
        for one in all {
            assert_eq!(one.join().unwrap(), "access 1");
        }
        assert_eq!(fake.requests(), 2);
        // The service has changed its mind before the time is over.
        for _ in 0..2 {
            let renewed = login.http.wait(login.renew("access 1"));
            assert_eq!(renewed.unwrap(), "access 2");
        }
        assert_eq!(
            *kept.lock().unwrap(),
            ["refresh 0", "refresh 1", "refresh 2"]
        );
        // Somebody has logged this program out.
        fake.state.lock().unwrap().refresh = "none".into();
        let refusal = login.http.wait(login.renew("access 2")).unwrap_err();
        assert_eq!(refusal.kind, ErrorKind::AuthFailed);
    }

    #[test]
    fn answers_of_services_are_understood() {
        let time = |text: &str| seconds(&serde_json::from_str(text).unwrap());
        assert_eq!(time("3599"), Some(Duration::from_secs(3599)));
        assert_eq!(time("\"3599\""), Some(Duration::from_secs(3599)));
        assert_eq!(time("null"), None);
        let refusal = |text: &str| refusal(&serde_json::from_str(text).unwrap(), "403");
        let error = refusal(r#"{"error":"invalid_client","error_description":"Unknown"}"#);
        assert_eq!((error.kind, &*error.message), (ErrorKind::Other, "Unknown"));
        let error = refusal(r#"{"error":{"code":403}}"#);
        assert_eq!(error.message, "the service refused the login: 403");
    }
}
