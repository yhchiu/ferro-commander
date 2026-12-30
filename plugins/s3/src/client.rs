//! Requests to a server.

use crate::{
    sign::{self, Login, Subject},
    xml,
};
use bytes::Bytes;
use ferro_net::http::{Http, PATIENCE};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use reqwest::{
    Method, Response, Url,
    header::{AUTHORIZATION, DATE, RETRY_AFTER},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, UNIX_EPOCH},
};

/// How often a request is sent if the server is busy or the network fails.
const TRIES: u32 = 4;
/// How often a request is sent again with another region or time.
const CORRECTIONS: u32 = 3;
/// The longest time that a server can ask for before the next try.
const LONGEST_PAUSE: Duration = Duration::from_secs(30);
/// More seconds than this may not be between the clocks of both sides. Servers allow 900.
const CLOCK_TOLERANCE: i64 = 300;
/// Where Amazon keeps everything that does not say otherwise. Others do not care, or
/// tell the name that they want.
pub const DEFAULT_REGION: &str = "us-east-1";

/// Where the name of the bucket belongs in an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Wherever it works with this server.
    Automatic,
    Host,
    Path,
}

pub struct Settings {
    /// `None` for Amazon.
    pub server: Option<Url>,
    pub style: Style,
    /// `None` for what everybody may see.
    pub login: Option<Login>,
    /// Empty if the user does not know it.
    pub region: String,
    /// Fingerprint of a certificate the user has confirmed.
    pub trusted_certificate: String,
    /// Address of the proxy server, if there is one.
    pub proxy: String,
}

pub struct Client {
    pub http: Arc<Http>,
    server: Option<Url>,
    style: Style,
    login: Option<Login>,
    learned: Mutex<Learned>,
    /// Time before the first of several tries.
    pause: Duration,
}

/// What the server has told so far.
#[derive(Default)]
struct Learned {
    /// The region of everything else.
    region: String,
    /// Regions by the names of buckets.
    regions: BTreeMap<String, String>,
    /// Seconds that the clock of the server is ahead.
    ahead: i64,
}

/// What a request is made with. The server may know better.
struct Belief {
    region: String,
    /// Seconds that the clock of the server is ahead.
    ahead: i64,
}

/// An object, or a bucket if there is no key, or the server if there is no bucket either.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub bucket: String,
    pub key: String,
}

/// A request that can be sent more than once.
#[derive(Clone)]
pub struct Call {
    method: Method,
    place: Place,
    query: Vec<(&'static str, String)>,
    headers: Vec<(String, String)>,
    body: Bytes,
    patience: Duration,
    /// Whether to send it again if the network fails.
    is_persistent: bool,
}

impl Call {
    pub fn new(method: Method, place: &Place) -> Self {
        Self {
            method,
            place: place.clone(),
            query: Vec::new(),
            headers: Vec::new(),
            body: Bytes::new(),
            patience: PATIENCE,
            is_persistent: false,
        }
    }

    pub fn query(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.query.push((name, value.into()));
        self
    }

    /// The name has to be in small letters.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn headers(mut self, headers: &[(String, String)]) -> Self {
        self.headers.extend_from_slice(headers);
        self
    }

    /// Contents may take their time on the way.
    pub fn body(mut self, body: Bytes) -> Self {
        self.patience += Duration::from_secs(body.len() as u64 / (8 << 10));
        self.body = body;
        self
    }

    pub fn patience(mut self, patience: Duration) -> Self {
        self.patience = patience;
        self
    }

    pub fn persistent(mut self) -> Self {
        self.is_persistent = true;
        self
    }
}

/// Why the server did not do what it was asked for.
#[derive(Debug)]
pub struct Refusal {
    /// 0 if there was no answer.
    pub status: u16,
    pub code: String,
    pub error: VfsError,
}

impl From<Refusal> for VfsError {
    fn from(refusal: Refusal) -> Self {
        refusal.error
    }
}

impl From<VfsError> for Refusal {
    fn from(error: VfsError) -> Self {
        Self {
            status: 0,
            code: String::new(),
            error,
        }
    }
}

impl Refusal {
    fn is_temporary(&self) -> bool {
        let codes = [
            "SlowDown",
            "ServiceUnavailable",
            "InternalError",
            "ThrottlingException",
        ];
        matches!(self.status, 429 | 500 | 502..=504) || codes.contains(&&*self.code)
    }

    fn is_about_the_network(&self) -> bool {
        self.status == 0
            && matches!(
                self.error.kind,
                ErrorKind::ConnectionFailed | ErrorKind::Timeout
            )
    }
}

fn kind_of(status: u16, code: &str, message: &str) -> ErrorKind {
    match code {
        "NoSuchKey" | "NoSuchBucket" | "NoSuchUpload" => ErrorKind::NotFound,
        "InvalidAccessKeyId"
        | "SignatureDoesNotMatch"
        | "InvalidToken"
        | "ExpiredToken"
        | "InvalidSecurity" => ErrorKind::AuthFailed,
        // Garage has only one code for everything about the login.
        "AccessDenied"
            if message.contains("Invalid signature") || message.contains("No such key:") =>
        {
            ErrorKind::AuthFailed
        }
        "BucketAlreadyExists"
        | "BucketAlreadyOwnedByYou"
        | "PreconditionFailed"
        | "ConditionalRequestConflict" => ErrorKind::AlreadyExists,
        "BucketNotEmpty" => ErrorKind::NotEmpty,
        "KeyTooLongError" | "InvalidBucketName" | "InvalidURI" => ErrorKind::InvalidName,
        "QuotaExceeded" | "StorageFull" | "InsufficientStorage" | "XMinioStorageFull" => {
            ErrorKind::NoSpace
        }
        "RequestTimeout" => ErrorKind::Timeout,
        _ => match status {
            401 => ErrorKind::AuthFailed,
            403 => ErrorKind::PermissionDenied,
            404 | 410 => ErrorKind::NotFound,
            405 | 501 => ErrorKind::Unsupported,
            407 => ErrorKind::ConnectionFailed,
            408 | 504 => ErrorKind::Timeout,
            412 => ErrorKind::AlreadyExists,
            507 => ErrorKind::NoSpace,
            _ => ErrorKind::Other,
        },
    }
}

fn error(kind: ErrorKind, code: &str, message: String) -> VfsError {
    match code {
        "EntityTooLarge" => VfsError::too_large(message),
        _ => VfsError::new(kind, message),
    }
}

/// What to do differently the next time.
#[derive(Default)]
struct Hints {
    region: Option<String>,
    /// Seconds since 1970 by the clock of the server.
    time: Option<i64>,
    pause: Option<Duration>,
}

/// The region that the name of a server speaks of, as in `s3.eu-west-3.example`.
fn region_of(host: &str) -> Option<&str> {
    let mut parts = host.split('.');
    let region = parts
        .next()
        .filter(|first| *first == "s3")
        .and(parts.next())?;
    (region.contains('-') && parts.count() > 1).then_some(region)
}

impl Client {
    pub fn new(settings: Settings) -> Result<Self> {
        let http = Http::new("s3", &settings.trusted_certificate, &settings.proxy)?;
        let host = settings.server.as_ref().and_then(Url::host_str);
        let region = match host.and_then(region_of) {
            Some(region) if settings.region.is_empty() => region.to_owned(),
            None if settings.region.is_empty() => DEFAULT_REGION.to_owned(),
            _ => settings.region,
        };
        Ok(Self {
            http: Arc::new(http),
            server: settings.server,
            style: settings.style,
            login: settings.login,
            learned: Mutex::new(Learned {
                region,
                ..Learned::default()
            }),
            pause: Duration::from_millis(500),
        })
    }

    fn learned(&self) -> MutexGuard<'_, Learned> {
        self.learned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_amazon(&self) -> bool {
        self.server.is_none()
    }

    pub fn region(&self, bucket: &str) -> String {
        self.belief(bucket).region
    }

    fn belief(&self, bucket: &str) -> Belief {
        let learned = self.learned();
        let region = learned.regions.get(bucket).unwrap_or(&learned.region);
        Belief {
            region: region.clone(),
            ahead: learned.ahead,
        }
    }

    /// How the user can get here, without the bucket.
    pub fn label(&self) -> String {
        match &self.server {
            Some(server) => format!("s3+{}", server.as_str().trim_end_matches('/')),
            None => "s3:/".to_owned(),
        }
    }

    /// The address for a request: the beginning, the path, and the query.
    fn address(&self, call: &Call, region: &str) -> Result<Url> {
        let bucket = &call.place.bucket;
        let in_host = !bucket.is_empty()
            && match self.style {
                // The certificate of Amazon is not good for names with dots.
                Style::Automatic => self.is_amazon() && !bucket.contains('.'),
                Style::Host => true,
                Style::Path => false,
            };
        let (scheme, host, port) = match &self.server {
            Some(server) => (
                server.scheme(),
                server.host_str().unwrap_or_default().to_owned(),
                server.port(),
            ),
            None => {
                let end = if region.starts_with("cn-") { ".cn" } else { "" };
                ("https", format!("s3.{region}.amazonaws.com{end}"), None)
            }
        };
        let host = if in_host {
            format!("{bucket}.{host}")
        } else {
            host
        };
        let port = port.map_or(String::new(), |port| format!(":{port}"));
        let mut path = String::new();
        if !in_host && !bucket.is_empty() {
            path = format!("/{}", sign::encode_value(bucket));
        }
        if !call.place.key.is_empty() || path.is_empty() {
            path = format!("{path}/{}", sign::encode(&call.place.key));
        }
        let mut pairs: Vec<_> = call
            .query
            .iter()
            .map(|(name, value)| (sign::encode_value(name), sign::encode_value(value)))
            .collect();
        // The signature needs this order.
        pairs.sort();
        let pairs: Vec<_> = pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let mark = if pairs.is_empty() { "" } else { "?" };
        let text = format!("{scheme}://{host}{port}{path}{mark}{}", pairs.join("&"));
        let url = Url::parse(&text).map_err(|error| VfsError::other(format!("{text}: {error}")))?;
        // Addresses cannot have parts with nothing but dots.
        if url.path() != path {
            return Err(ErrorKind::InvalidName.into());
        }
        Ok(url)
    }

    async fn send_once(&self, call: &Call, payload: &str, belief: &Belief) -> Result<Response> {
        let region = &*belief.region;
        let url = self.address(call, region)?;
        let mut request = self.http.request(call.method.clone(), url.clone());
        for (name, value) in &call.headers {
            request = request.header(name, value);
        }
        if let Some(login) = &self.login {
            let host = url.host_str().unwrap_or_default();
            let host = match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            };
            let time = sign::time_stamp(sign::now() + belief.ahead);
            let own = [("x-amz-content-sha256", payload), ("x-amz-date", &time)];
            for (name, value) in own {
                request = request.header(name, value);
            }
            let mut headers = call.headers.clone();
            let more = [("host", &*host)].into_iter().chain(own);
            headers.extend(more.map(|(name, value)| (name.to_owned(), value.to_owned())));
            let subject = Subject {
                method: call.method.as_str(),
                path: url.path(),
                query: url.query().unwrap_or_default(),
                headers: &headers,
                payload,
                region,
            };
            request = request.header(AUTHORIZATION, login.sign(&subject, &time));
        }
        let request = request.body(call.body.clone()).build();
        let request = request.map_err(|error| self.http.explain(error))?;
        self.http.send(request, call.patience).await
    }

    async fn refusal(&self, response: Response) -> (Refusal, Hints) {
        let status = response.status();
        let header = |name: &str| {
            let value = response.headers().get(name)?.to_str().ok()?;
            Some(value.to_owned())
        };
        let time = header(DATE.as_str()).and_then(|date| httpdate::parse_http_date(&date).ok());
        let time = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        let pause = header(RETRY_AFTER.as_str()).and_then(|pause| pause.parse().ok());
        let mut hints = Hints {
            region: header("x-amz-bucket-region"),
            time: time.map(|time| time.as_secs() as i64),
            pause: pause.map(|pause| Duration::from_secs(pause).min(LONGEST_PAUSE)),
        };
        let text = self.http.text(response).await.unwrap_or_default();
        let complaint = xml::complaint(&text).unwrap_or_default();
        hints.region = hints.region.or(complaint.region);
        let kind = kind_of(status.as_u16(), &complaint.code, &complaint.message);
        let message = match (&*complaint.message, &*complaint.code) {
            ("", "") => status.to_string(),
            ("", code) => code.to_owned(),
            (message, _) => message.to_owned(),
        };
        let refusal = Refusal {
            status: status.as_u16(),
            error: error(kind, &complaint.code, message),
            code: complaint.code,
        };
        (refusal, hints)
    }

    /// Whether another try makes sense because of what the server has told. `belief` is
    /// what the request was made with. Others may know better by now.
    fn learn(&self, bucket: &str, belief: &Belief, status: u16, hints: &Hints) -> bool {
        let mut learned = self.learned();
        let region = hints.region.as_ref();
        if let Some(region) = region.filter(|region| **region != belief.region) {
            if self.is_amazon() {
                learned.regions.insert(bucket.to_owned(), region.clone());
            } else {
                // Others have only one.
                learned.region = region.clone();
            }
            return true;
        }
        // Some servers do not say that this is the reason.
        let ahead = hints.time.map(|time| time - sign::now());
        if let Some(ahead) = ahead.filter(|_| status == 403)
            && (ahead - belief.ahead).abs() > CLOCK_TOLERANCE
        {
            learned.ahead = ahead;
            return true;
        }
        false
    }

    /// Sends a request until there is an answer that counts. It is a success.
    pub async fn send(&self, call: &Call) -> Result<Response, Refusal> {
        let payload = self.login.as_ref().map(|_| sign::checksum(&call.body));
        let payload = payload.unwrap_or_default();
        let (mut tries, mut corrections) = (0, 0);
        loop {
            let bucket = &call.place.bucket;
            let belief = self.belief(bucket);
            let (refusal, hints) = match self.send_once(call, &payload, &belief).await {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response) => self.refusal(response).await,
                Err(error) => (error.into(), Hints::default()),
            };
            let can_correct = corrections < CORRECTIONS;
            if can_correct && self.learn(bucket, &belief, refusal.status, &hints) {
                corrections += 1;
                continue;
            }
            let is_worth_it =
                refusal.is_temporary() || call.is_persistent && refusal.is_about_the_network();
            tries += 1;
            if tries == TRIES || !is_worth_it {
                return Err(refusal);
            }
            log::info!("another try after: {}", refusal.error);
            let pause = self.pause * 2_u32.pow(tries - 1);
            tokio::time::sleep(hints.pause.unwrap_or(pause)).await;
        }
    }

    /// The same for requests that the server may refuse after it has begun to answer.
    pub async fn text(&self, call: &Call) -> Result<String, Refusal> {
        let mut tries = 0;
        loop {
            let response = self.send(call).await?;
            let text = self.http.text_within(response, call.patience).await?;
            let Some(complaint) = xml::complaint(&text) else {
                return Ok(text);
            };
            let kind = kind_of(500, &complaint.code, &complaint.message);
            let refusal = Refusal {
                status: 200,
                error: error(kind, &complaint.code, complaint.message),
                code: complaint.code,
            };
            tries += 1;
            if tries == TRIES || !refusal.is_temporary() {
                return Err(refusal);
            }
            tokio::time::sleep(self.pause * 2_u32.pow(tries - 1)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
    };

    /// Answers requests one after the other, and returns what came.
    fn server(answers: &[&str]) -> (Url, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let answers: Vec<_> = answers.iter().map(|answer| answer.to_string()).collect();
        let work = move || {
            let answer = |answer: String| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut head).unwrap() > 0, "{head}");
                }
                let len = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "));
                let mut body = vec![0; len.map_or(0, |len| len.parse().unwrap())];
                reader.read_exact(&mut body).unwrap();
                let (head_of_answer, body_of_answer) = answer.split_once('|').unwrap();
                let len = body_of_answer.len();
                let head_of_answer = head_of_answer.replace('\n', "\r\n");
                write!(
                    stream,
                    "HTTP/1.1 {head_of_answer}\r\nconnection: close\r\n\
                     content-length: {len}\r\n\r\n{body_of_answer}"
                )
                .unwrap();
                head + &String::from_utf8(body).unwrap()
            };
            answers.into_iter().map(answer).collect()
        };
        (Url::parse(&url).unwrap(), thread::spawn(work))
    }

    fn client(server: Option<Url>, style: Style) -> Client {
        let client = Client::new(Settings {
            server,
            style,
            login: Some(Login {
                key: "tester".into(),
                secret: "not-a-secret".into(),
            }),
            region: String::new(),
            trusted_certificate: String::new(),
            proxy: String::new(),
        });
        Client {
            pause: Duration::from_millis(1),
            ..client.unwrap()
        }
    }

    fn place(bucket: &str, key: &str) -> Place {
        Place {
            bucket: bucket.into(),
            key: key.into(),
        }
    }

    /// Sends a request to a server with these answers.
    fn send(answers: &[&str], call: Call) -> (Result<String, Refusal>, Client, Vec<String>) {
        let (url, requests) = server(answers);
        let client = client(Some(url), Style::Automatic);
        let result = client.http.wait(client.text(&call));
        (result, client, requests.join().unwrap())
    }

    fn get() -> Call {
        Call::new(Method::GET, &place("b", "k"))
    }

    #[test]
    fn addresses_are_built() {
        let server = |url| Some(Url::parse(url).unwrap());
        let address = |server: Option<Url>, style, bucket, key| {
            let call = Call::new(Method::GET, &place(bucket, key));
            let client = client(server, style);
            let url = client.address(&call, &client.region(bucket));
            url.map(|url| url.to_string()).unwrap_or_default()
        };
        use Style::*;
        let amazon = |bucket, key| address(None, Automatic, bucket, key);
        assert_eq!(amazon("", ""), "https://s3.us-east-1.amazonaws.com/");
        assert_eq!(amazon("b", ""), "https://b.s3.us-east-1.amazonaws.com/");
        assert_eq!(
            amazon("b.example", "a b/"),
            "https://s3.us-east-1.amazonaws.com/b.example/a%20b/"
        );
        let own = |style, key| address(server("http://files.example:9000"), style, "b", key);
        assert_eq!(own(Automatic, ""), "http://files.example:9000/b");
        assert_eq!(own(Host, "k"), "http://b.files.example:9000/k");
        assert_eq!(own(Path, "?#%"), "http://files.example:9000/b/%3F%23%25");
        // Such names would lead elsewhere.
        assert_eq!(own(Path, "a/../../other"), "");

        let call = get()
            .query("prefix", "a/ ")
            .query("delimiter", "/")
            .query("x", "");
        let url = client(None, Path).address(&call, "cn-north-1").unwrap();
        assert_eq!(url.host_str(), Some("s3.cn-north-1.amazonaws.com.cn"));
        assert_eq!(url.query(), Some("delimiter=%2F&prefix=a%2F%20&x="));
    }

    #[test]
    fn names_of_servers_tell_the_region() {
        assert_eq!(region_of("s3.eu-west-3.example"), None);
        assert_eq!(region_of("s3.eu-west-3.files.example"), Some("eu-west-3"));
        assert_eq!(region_of("s3.files.example.org"), None);
        assert_eq!(region_of("files.eu-west-3.files.example"), None);
    }

    #[test]
    fn busy_servers_get_another_try() {
        let answers = [
            "503 Slow Down\n|<Error><Code>SlowDown</Code></Error>",
            "500 Oops\nretry-after: 0|",
            "200 OK\n|<Error><Code>InternalError</Code></Error>",
            "200 OK\n|fine",
        ]
        .map(|answer| answer.replace("\n|", "|"));
        let answers = answers.each_ref().map(String::as_str);
        let (result, _, requests) = send(&answers, get());
        assert_eq!(result.unwrap(), "fine");
        assert!(
            requests[0].starts_with("GET /b/k HTTP/1.1\r\n"),
            "{}",
            requests[0]
        );

        let busy = "429 Too Many Requests|";
        let refusal = send(&[busy; TRIES as usize], get()).0.unwrap_err();
        assert_eq!(refusal.status, 429);
        let refusal = send(&["404 Not Found|"], get()).0.unwrap_err();
        assert_eq!(refusal.error.kind, ErrorKind::NotFound);
        assert_eq!(refusal.error.message, "404 Not Found");
    }

    #[test]
    fn servers_tell_the_region() {
        let answers = [
            "400 Bad Request|<Error><Code>X</Code><Region>garage</Region></Error>",
            "200 OK|",
        ];
        let (result, client, requests) = send(&answers, get());
        result.unwrap();
        assert!(requests[0].contains("/us-east-1/s3/aws4_request"));
        assert!(requests[1].contains("/garage/s3/aws4_request"));
        assert_eq!(client.region("other"), "garage");

        // Nothing helps if the server changes its mind all the time.
        let region = |name| format!("301 Moved Permanently\nx-amz-bucket-region: {name}|");
        let answers = [region("a"), region("b"), region("a"), region("b")];
        let answers = answers.each_ref().map(String::as_str);
        assert_eq!(send(&answers, get()).0.unwrap_err().status, 301);

        // Others may have found out in the meantime.
        let belief = client.belief("b");
        let hints = Hints {
            region: Some("elsewhere".into()),
            ..Hints::default()
        };
        assert!(client.learn("b", &belief, 400, &hints));
        assert!(client.learn("b", &belief, 400, &hints));
        assert!(!client.learn("b", &client.belief("b"), 400, &hints));
    }

    #[test]
    fn wrong_clocks_do_not_matter() {
        let answers = [
            "403 Forbidden\ndate: Fri, 24 May 2013 00:00:00 GMT|",
            "200 OK|",
        ];
        let (result, _, requests) = send(&answers, get());
        result.unwrap();
        assert!(
            requests[1].contains("x-amz-date: 20130524T0000"),
            "{}",
            requests[1]
        );
    }

    #[test]
    fn conditions_are_left_out_if_they_are_not_known() {
        let (url, requests) = server(&["501 Not Implemented|", "200 OK|"]);
        let client = client(Some(url), Style::Automatic);
        let condition = [("if-none-match".to_owned(), "*".to_owned())];
        let place = place("b", "k");
        let put = client.put(&place, Bytes::from("text"), &[], &condition);
        client.http.wait(put).unwrap();
        let requests = requests.join().unwrap();
        assert!(
            requests[0].contains("if-none-match: *\r\n"),
            "{}",
            requests[0]
        );
        assert!(!requests[1].contains("if-none-match"), "{}", requests[1]);
        assert!(requests[1].ends_with("text"));
    }

    #[test]
    fn errors_have_the_right_kind() {
        let kind = |status, code| kind_of(status, code, "");
        assert_eq!(kind(404, "NoSuchKey"), ErrorKind::NotFound);
        assert_eq!(kind(403, "AccessDenied"), ErrorKind::PermissionDenied);
        assert_eq!(kind(403, "InvalidAccessKeyId"), ErrorKind::AuthFailed);
        assert_eq!(kind(412, ""), ErrorKind::AlreadyExists);
        assert_eq!(kind(400, "Other"), ErrorKind::Other);
        let garage = "Forbidden: Invalid signature";
        assert_eq!(kind_of(403, "AccessDenied", garage), ErrorKind::AuthFailed);
    }
}
