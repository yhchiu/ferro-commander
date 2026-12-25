//! Stands in for the internet: a proxy server that answers in the name of the services,
//! as far as rclone wants something from them. Also used by the tests of the program.

pub mod services;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
};

const NAMES: [&str; 6] = [
    "oauth2.googleapis.com",
    "www.googleapis.com",
    "login.microsoftonline.com",
    "graph.microsoft.com",
    "api.dropboxapi.com",
    "content.dropboxapi.com",
];

pub struct Request {
    pub method: String,
    /// With the name of the server, and without the question.
    pub address: String,
    /// The parameters in the address.
    pub question: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn ask(&self, key: &str) -> &str {
        self.question.get(key).map_or("", String::as_str)
    }
}

/// The status and the contents.
pub struct Answer(pub u16, pub Vec<u8>);

/// Says that the contents break off.
pub const BROKEN: u16 = 299;

impl From<serde_json::Value> for Answer {
    fn from(value: serde_json::Value) -> Self {
        Answer(200, value.to_string().into_bytes())
    }
}

/// Answers requests, one at a time.
pub type Service = Box<dyn FnMut(&Request) -> Answer + Send>;

pub struct Internet {
    /// Where the proxy server is.
    pub address: String,
    service: Arc<Mutex<Service>>,
}

/// Undoes `%xx` and `+`.
pub fn decode(text: &str) -> String {
    let text = text.replace('+', " ");
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(&part[..2], 16).unwrap());
        bytes.extend(part[2..].bytes());
    }
    String::from_utf8(bytes).unwrap()
}

pub fn parameters(text: &str) -> BTreeMap<String, String> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(key, value)| (decode(key), decode(value)))
        .collect()
}

/// Reads a request, or `None` if there are no more.
fn read(reader: &mut impl BufRead, host: &str) -> Option<Request> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let (method, target) = (words.next()?.to_owned(), words.next()?.to_owned());
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            break;
        };
        headers.insert(name.to_lowercase(), value.to_owned());
    }
    let mut body = Vec::new();
    if let Some(length) = headers.get("content-length") {
        body.resize(length.parse().unwrap(), 0);
        reader.read_exact(&mut body).ok()?;
    } else if headers.contains_key("transfer-encoding") {
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            let length = usize::from_str_radix(line.trim(), 16).ok()?;
            let start = body.len();
            body.resize(start + length + 2, 0);
            reader.read_exact(&mut body[start..]).ok()?;
            body.truncate(start + length);
            if length == 0 {
                break;
            }
        }
    }
    let (path, question) = target.split_once('?').unwrap_or((&target, ""));
    Some(Request {
        method,
        address: format!("{host}{}", decode(path)),
        question: parameters(question),
        headers,
        body,
    })
}

/// The settings for encryption, with a certificate that rclone trusts because it gets to
/// know the file for that.
fn encryption() -> Arc<ServerConfig> {
    static KNOWN: OnceLock<Arc<ServerConfig>> = OnceLock::new();
    let make = || {
        let mut authority = CertificateParams::new(Vec::new()).unwrap();
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let certificate = authority.self_signed(&key).unwrap();
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("authority.pem");
        std::fs::write(&file, certificate.pem()).unwrap();
        // SAFETY: nothing here but Rust itself looks at the environment, and that waits.
        unsafe { std::env::set_var("SSL_CERT_FILE", &file) };
        let issuer = Issuer::new(authority, key);
        let key = KeyPair::generate().unwrap();
        let names = NAMES.map(str::to_owned).to_vec();
        let certificate = CertificateParams::new(names).unwrap();
        let certificate = certificate.signed_by(&key, &issuer).unwrap();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der()));
        #[allow(
            deprecated,
            reason = "ring cross-compiles to Windows with only a C compiler"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ServerConfig::builder_with_provider(provider);
        let config = config.with_safe_default_protocol_versions().unwrap();
        let config = config.with_no_client_auth();
        Arc::new(
            config
                .with_single_cert(vec![certificate.der().clone()], key)
                .unwrap(),
        )
    };
    KNOWN.get_or_init(make).clone()
}

fn serve(mut line: TcpStream, service: &Mutex<Service>) -> Option<()> {
    let mut reader = BufReader::new(line.try_clone().ok()?);
    let request = read(&mut reader, "")?;
    let host = request.address.split(':').next()?.to_owned();
    if request.method != "CONNECT" || !NAMES.contains(&&*host) {
        eprintln!("somebody wants {} {}", request.method, request.address);
        line.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").ok()?;
        return None;
    }
    line.write_all(b"HTTP/1.1 200 OK\r\n\r\n").ok()?;
    let session = ServerConnection::new(encryption()).unwrap();
    let mut stream = BufReader::new(StreamOwned::new(session, line));
    while let Some(request) = read(&mut stream, &host) {
        let Answer(status, body) = locked(service)(&request);
        let is_broken = status == BROKEN;
        let head = format!(
            "HTTP/1.1 {} Whatever\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n",
            if is_broken { 200 } else { status },
            body.len() + usize::from(is_broken)
        );
        let out = stream.get_mut();
        out.write_all(head.as_bytes()).ok()?;
        out.write_all(&body).ok()?;
        out.flush().ok()?;
        if is_broken {
            break;
        }
    }
    None
}

pub fn locked<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Internet {
    pub fn new(service: Service) -> Self {
        encryption();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let service = Arc::new(Mutex::new(service));
        let shared = service.clone();
        thread::spawn(move || {
            for line in listener.incoming().flatten() {
                let service = shared.clone();
                thread::spawn(move || serve(line, &service));
            }
        });
        Self { address, service }
    }

    /// Lets another one answer from now on.
    pub fn change(&self, service: Service) {
        *locked(&self.service) = service;
    }
}
