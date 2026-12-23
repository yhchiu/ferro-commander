//! Logging in to real servers. Run by `scripts/integration-tests.sh`.

use crate::{
    Settings,
    fs::SftpFs,
    host_key::{Known, TRUSTED_KEY},
    login::{PASSPHRASE, Secrets},
    session::Session,
};
use ferro_plugin::{
    Answer, Question, User, keys,
    vfs::{ErrorKind, Result, Vfs},
};
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

const RIGHT: &str = "not-a-secret";

/// Offers keys, and also takes the password.
const USUAL: u16 = 2242;
/// Asks in its own words.
const DIALOG: u16 = 2243;
/// Wants a key and a password.
const BOTH: u16 = 2244;
/// Has another key and little patience.
const IMPATIENT: u16 = 2245;
/// Knows only what was usual long ago.
const OLD: u16 = 2246;

/// Trusts every server, and gives these answers to the other questions in turn.
struct Person {
    answers: Mutex<Vec<&'static str>>,
    asked: Mutex<Vec<Question>>,
    pause: Duration,
}

impl Person {
    fn new(answers: &[&'static str]) -> Self {
        let answers: Vec<_> = answers.iter().rev().copied().collect();
        Self {
            answers: Mutex::new(answers),
            asked: Mutex::default(),
            pause: Duration::ZERO,
        }
    }

    /// Labels of the fields of all questions.
    fn labels(self) -> Vec<String> {
        assert!(self.answers.into_inner().unwrap().is_empty());
        let asked = self.asked.into_inner().unwrap();
        let fields = asked.iter().flat_map(|question| &question.fields);
        fields
            .map(|field| field.label.get("en").to_owned())
            .collect()
    }
}

impl User for Person {
    fn ask(&self, question: &Question) -> Result<Answer> {
        if question.fields.is_empty() {
            assert!(question.is_risky && question.detail.contains("SHA256:"));
            return Ok(Answer::default());
        }
        self.asked.lock().unwrap().push(question.clone());
        std::thread::sleep(self.pause);
        let mut answers = self.answers.lock().unwrap();
        let answer = answers.pop().ok_or(ErrorKind::Cancelled)?;
        let values = question.fields.iter();
        let values = values.map(|field| (field.key.clone(), answer.to_owned()));
        Ok(Answer {
            values: values.collect(),
        })
    }
}

fn server(port: u16) -> Settings {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    Settings {
        user: "tester".into(),
        ..Settings::new(&host, port)
    }
}

fn key(name: &str) -> PathBuf {
    let folder = std::env::var_os("FERRO_TEST_KEYS").expect("run scripts/integration-tests.sh");
    PathBuf::from(folder).join(name)
}

fn connect(settings: Settings, secrets: Secrets, user: &dyn User) -> Result<SftpFs> {
    let known = Known::new(&settings, "");
    SftpFs::new(Session::connect(settings, known, secrets, user)?, "")
}

fn password(text: &str) -> Secrets {
    Secrets::new(Some(text.into()), None)
}

fn passphrase(text: &str) -> Secrets {
    Secrets::new(None, Some(text.into()))
}

#[test]
#[ignore = "needs servers"]
fn passwords_are_asked_for_until_they_are_right() {
    let user = Person::new(&["wrong", RIGHT]);
    let fs = connect(server(USUAL), Secrets::default(), &user).unwrap();
    assert_eq!(fs.home().as_str(), "/home/tester");
    let host = server(USUAL).host;
    assert_eq!(fs.label(), format!("sftp://tester@{host}:{USUAL}"));
    {
        let asked = user.asked.lock().unwrap();
        assert_eq!(asked[0].text.get("en"), "");
        assert!(asked[1].text.get("en").contains("not right"));
        assert_eq!(asked[0].fields[0].key, keys::PASSWORD);
    }
    assert_eq!(user.labels(), ["Password"; 2]);

    let user = Person::new(&["wrong"; 3]);
    let refusal = connect(server(USUAL), Secrets::default(), &user).err();
    assert_eq!(refusal.unwrap().kind, ErrorKind::AuthFailed);
    assert_eq!(user.labels().len(), 3);
}

#[test]
#[ignore = "needs servers"]
fn a_typed_password_needs_no_question() {
    let user = Person::new(&[]);
    connect(server(USUAL), password(RIGHT), &user).unwrap();
    let refusal = connect(server(USUAL), password("wrong"), &user).err();
    assert_eq!(refusal.unwrap().kind, ErrorKind::AuthFailed);
    connect(server(DIALOG), password(RIGHT), &user).unwrap();
    let refusal = connect(server(DIALOG), password("wrong"), &user).err();
    assert_eq!(refusal.unwrap().kind, ErrorKind::AuthFailed);
    assert!(user.labels().is_empty());
}

#[test]
#[ignore = "needs servers"]
fn servers_ask_in_their_own_words() {
    let user = Person::new(&["wrong", RIGHT]);
    connect(server(DIALOG), Secrets::default(), &user).unwrap();
    assert_eq!(user.asked.lock().unwrap()[0].fields[0].key, keys::PASSWORD);
    let labels = user.labels();
    assert!(
        labels.len() == 2 && labels[0].contains("Password"),
        "{labels:?}"
    );
}

/// Remembers what the user would, and says no if told so.
struct Careful {
    trusts: bool,
    asked: Mutex<Vec<Question>>,
}

impl User for Careful {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.asked.lock().unwrap().push(question.clone());
        let answer = self.trusts.then(Answer::default);
        answer.ok_or_else(|| ErrorKind::Cancelled.into())
    }
}

#[test]
#[ignore = "needs servers"]
fn another_key_than_before_is_refused() {
    // Goes on without logging in, which is not what this is about.
    let judge = |port: u16, trusted: &str, trusts: bool| {
        let settings = server(port);
        let user = Careful {
            trusts,
            asked: Mutex::default(),
        };
        let known = Known::new(&settings, trusted);
        let result = Session::connect(settings, known, password(RIGHT), &user);
        (result.map(drop), user.asked.into_inner().unwrap())
    };
    let (result, asked) = judge(USUAL, "", false);
    assert_eq!(result.unwrap_err().kind, ErrorKind::UntrustedCertificate);
    assert_eq!(asked[0].title.get("en"), "Unknown server");

    let (result, asked) = judge(USUAL, "", true);
    result.unwrap();
    let trusted = &asked[0].remember[TRUSTED_KEY];
    let (result, asked) = judge(USUAL, trusted, false);
    result.unwrap();
    assert!(asked.is_empty());

    // The other server claims to be this one.
    let pretended = trusted.replace(&USUAL.to_string(), &IMPATIENT.to_string());
    let (result, asked) = judge(IMPATIENT, &pretended, false);
    assert_eq!(result.unwrap_err().kind, ErrorKind::UntrustedCertificate);
    assert!(asked[0].title.get("en").contains("has changed"));
    let (result, asked) = judge(IMPATIENT, &pretended, true);
    result.unwrap();
    let (result, _) = judge(IMPATIENT, &asked[0].remember[TRUSTED_KEY], false);
    result.unwrap();
}

#[test]
#[ignore = "needs servers"]
fn files_with_keys_open_the_door() {
    let with = |name: &str| Settings {
        key_file: Some(key(name)),
        ..server(USUAL)
    };
    let nobody = Person::new(&[]);
    connect(with("plain"), Secrets::default(), &nobody).unwrap();
    for name in ["locked", "old-format", "locked.ppk"] {
        connect(with(name), passphrase(RIGHT), &nobody).unwrap();
        let user = Person::new(&["wrong", RIGHT]);
        connect(with(name), Secrets::default(), &user).unwrap();
        assert_eq!(user.asked.lock().unwrap()[0].fields[0].key, PASSPHRASE);
        assert_eq!(user.labels()[0], format!("Passphrase of the key {name}"));
    }
    // Nobody has to unlock a key that the server does not know.
    let user = Person::new(&[RIGHT]);
    connect(with("not-known"), Secrets::default(), &user).unwrap();
    assert_eq!(user.labels(), ["Password"]);

    let refusal = connect(with("missing"), Secrets::default(), &nobody).err();
    let refusal = refusal.unwrap();
    assert_eq!(refusal.kind, ErrorKind::AuthFailed);
    assert!(refusal.message.contains("missing"), "{refusal}");
}

#[test]
#[ignore = "needs servers"]
fn usual_files_and_agents_are_tried() {
    let folder = tempfile::tempdir().unwrap();
    let mut settings = server(USUAL);
    settings.ssh_folder = Some(folder.path().to_owned());
    let nobody = Person::new(&[]);
    let refusal = connect(settings.clone(), Secrets::default(), &nobody).err();
    assert_eq!(refusal.unwrap().kind, ErrorKind::AuthFailed);
    std::fs::copy(key("plain"), folder.path().join("id_ed25519")).unwrap();
    let nobody = Person::new(&[]);
    connect(settings, Secrets::default(), &nobody).unwrap();
    assert!(nobody.labels().is_empty());

    #[cfg(unix)]
    {
        let mut settings = server(USUAL);
        settings.agent = Some(key("agent").into());
        let nobody = Person::new(&[]);
        connect(settings, Secrets::default(), &nobody).unwrap();
        assert!(nobody.labels().is_empty());
    }
}

#[test]
#[ignore = "needs servers"]
fn a_server_can_want_a_key_and_a_password() {
    let mut settings = server(BOTH);
    settings.key_file = Some(key("locked"));
    let user = Person::new(&[RIGHT, "wrong", RIGHT]);
    connect(settings.clone(), Secrets::default(), &user).unwrap();
    assert_eq!(
        user.labels(),
        ["Passphrase of the key locked", "Password", "Password"]
    );
    let nobody = Person::new(&[]);
    let secrets = Secrets::new(Some(RIGHT.into()), Some(RIGHT.into()));
    connect(settings, secrets, &nobody).unwrap();
    assert!(nobody.labels().is_empty());
}

#[test]
#[ignore = "needs servers"]
fn the_user_may_think_longer_than_the_server_waits() {
    let user = Person {
        pause: Duration::from_secs(3),
        ..Person::new(&[RIGHT])
    };
    connect(server(IMPATIENT), Secrets::default(), &user).unwrap();
    assert_eq!(user.labels(), ["Password"]);
}

#[test]
#[cfg(unix)]
#[ignore = "needs servers"]
fn too_many_keys_do_not_get_in_the_way() {
    let mut settings = server(IMPATIENT);
    settings.agent = Some(key("crowded-agent").into());
    let user = Person::new(&[RIGHT]);
    connect(settings, Secrets::default(), &user).unwrap();
    assert_eq!(user.labels(), ["Password"]);
}

#[test]
#[ignore = "needs servers"]
fn old_servers_still_work() {
    let user = Person::new(&[]);
    connect(server(OLD), password(RIGHT), &user).unwrap();
}

#[test]
fn a_server_that_is_not_there_is_reported() {
    // Nothing listens on this port, which belongs to this test alone.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let start = Instant::now();
    let user = Person::new(&[]);
    let settings = Settings::new("127.0.0.1", port);
    let failure = connect(settings, Secrets::default(), &user).err().unwrap();
    assert_eq!(failure.kind, ErrorKind::ConnectionFailed, "{failure}");
    assert!(start.elapsed() < Duration::from_secs(5));
}
