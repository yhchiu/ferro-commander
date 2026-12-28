//! The dialog for programs of the desktop portal, which all kinds of desktops have.

use std::{
    fs::{File, OpenOptions},
    io,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
};
use zbus::{
    Error,
    blocking::{Connection, Proxy, proxy},
    proxy::CacheProperties,
    zvariant::{Fd, OwnedObjectPath, Value},
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const PROGRAMS: &str = "org.freedesktop.portal.OpenURI";
/// Older ones open the file themselves if the user has often made the same choice.
const FIRST_THAT_ASKS: u32 = 3;
/// There is one dialog for each connection.
const TOKEN: &str = "ferro_commander";

fn proxy<'a>(
    connection: &Connection,
    path: impl Into<String>,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    proxy::Builder::new(connection)
        .destination(SERVICE)?
        .path(path.into())?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
}

/// Whether there is such a dialog. The desktop may have to start its portal for that.
pub fn exists() -> bool {
    let version = || {
        let connection = Connection::session()?;
        proxy(&connection, PATH, PROGRAMS)?.get_property::<u32>("version")
    };
    match version() {
        Ok(version) => version >= FIRST_THAT_ASKS,
        Err(error) => {
            log::info!("there is no desktop portal for programs: {error}");
            false
        }
    }
}

/// Lets the user choose a program that opens the file, and waits for that. `window` is the
/// number of the one below the dialog on X11.
pub fn ask(file: &Path, window: Option<usize>) -> io::Result<()> {
    let is_writable = is_writable(file)?;
    // Says which file it is, without opening it for anything.
    let mut options = OpenOptions::new();
    let file = options.read(true).custom_flags(libc::O_PATH).open(file)?;
    let failure = |error: Error| {
        log::warn!("the desktop portal cannot ask for a program: {error}");
        io::Error::other(crate::i18n::t().no_dialog_of_system)
    };
    match request(&file, is_writable, window).map_err(failure)? {
        // The user has chosen a program or none.
        0 | 1 => Ok(()),
        code => Err(failure(Error::Failure(format!("it answered {code}")))),
    }
}

fn is_writable(file: &Path) -> io::Result<bool> {
    let path = std::ffi::CString::new(file.as_os_str().as_bytes())?;
    // SAFETY: the path is NUL-terminated and outlives the call.
    Ok(unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

/// What the portal says about its dialog when that is gone.
fn request(file: &File, is_writable: bool, window: Option<usize>) -> zbus::Result<u32> {
    let connection = Connection::session()?;
    let name = connection.unique_name().map_or("", |name| name.as_str());
    let name = name.trim_start_matches(':').replace('.', "_");
    // The answer can come before the portal says where to expect it.
    let place = format!("{PATH}/request/{name}/{TOKEN}");
    let dialog = proxy(&connection, place, "org.freedesktop.portal.Request")?;
    let mut answers = dialog.receive_signal("Response")?;

    let parent = window.map_or(String::new(), |number| format!("x11:{number:x}"));
    let options = std::collections::HashMap::from([
        ("handle_token", Value::from(TOKEN)),
        ("writable", Value::from(is_writable)),
        ("ask", Value::from(true)),
    ]);
    let portal = proxy(&connection, PATH, PROGRAMS)?;
    let _: OwnedObjectPath = portal.call("OpenFile", &(parent, Fd::from(file), options))?;
    let answer = answers.next().ok_or(Error::InvalidReply)?;
    let (code, _): (u32, std::collections::HashMap<String, Value<'_>>) =
        answer.body().deserialize()?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::HashMap,
        path::PathBuf,
        sync::{Arc, Mutex},
    };
    use zbus::zvariant::{OwnedFd, OwnedValue};

    /// What a dialog was told.
    #[derive(Debug, PartialEq)]
    struct Asked {
        window: String,
        file: PathBuf,
        is_writable: bool,
        asks: bool,
    }

    /// A portal whose user is quick.
    struct Portal {
        version: u32,
        answer: Arc<Mutex<u32>>,
        asked: Arc<Mutex<Vec<Asked>>>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
    impl Portal {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            self.version
        }

        async fn open_file(
            &self,
            #[zbus(connection)] connection: &zbus::Connection,
            #[zbus(header)] header: zbus::message::Header<'_>,
            window: String,
            file: OwnedFd,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            use std::os::fd::AsRawFd;
            let option = |name: &str| options.get(name).map(|value| (**value).clone());
            let is_set = |name| option(name) == Some(Value::from(true));
            let link = format!("/proc/self/fd/{}", file.as_raw_fd());
            self.asked.lock().unwrap().push(Asked {
                window,
                file: std::fs::read_link(link).unwrap(),
                is_writable: is_set("writable"),
                asks: is_set("ask"),
            });
            let sender = header.sender().unwrap();
            let name = sender.trim_start_matches(':').replace('.', "_");
            let token = option("handle_token").unwrap();
            let token = <&str>::try_from(&token).unwrap();
            let place = OwnedObjectPath::try_from(format!("{PATH}/request/{name}/{token}"));
            let place = place.unwrap();
            let answer = (*self.answer.lock().unwrap(), HashMap::<&str, Value>::new());
            let interface = "org.freedesktop.portal.Request";
            connection
                .emit_signal(
                    Some(sender.as_str()),
                    &place,
                    interface,
                    "Response",
                    &answer,
                )
                .await?;
            Ok(place)
        }
    }

    /// Runs with a message bus that belongs to it alone. See `scripts/portal-tests.sh`.
    #[test]
    #[ignore = "needs a session bus without a portal"]
    fn the_portal_is_asked_for_programs() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("ein Bild.png");
        std::fs::write(&file, "").unwrap();
        assert!(!exists());
        assert!(ask(&file, None).is_err());

        let serve = |version| {
            let (answer, asked) = (Arc::default(), Arc::default());
            let portal = Portal {
                version,
                answer: Arc::clone(&answer),
                asked: Arc::clone(&asked),
            };
            let builder = zbus::blocking::connection::Builder::session().unwrap();
            let builder = builder.serve_at(PATH, portal).unwrap();
            let connection = builder.name(SERVICE).unwrap().build().unwrap();
            (connection, answer, asked)
        };
        let (old, ..) = serve(2);
        assert!(!exists());
        old.close().unwrap();

        let (_connection, answer, asked) = serve(FIRST_THAT_ASKS);
        assert!(exists());
        ask(&file, None).unwrap();
        // Nothing chosen
        *answer.lock().unwrap() = 1;
        ask(&file, Some(0x1a2b)).unwrap();
        let expected = |window: &str| Asked {
            window: window.to_owned(),
            file: file.canonicalize().unwrap(),
            is_writable: true,
            asks: true,
        };
        assert_eq!(*asked.lock().unwrap(), [expected(""), expected("x11:1a2b")]);

        *answer.lock().unwrap() = 2;
        assert!(ask(&file, None).is_err());
        assert!(ask(&folder.path().join("gone"), None).is_err());
    }
}
