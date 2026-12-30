//! rclone as a program that runs in the background.

use ferro_net::browser::random_letters;
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use std::{
    env,
    ffi::OsStr,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{RecvTimeoutError, channel},
    thread,
    time::{Duration, Instant},
};

/// How long it may take until rclone listens.
const PATIENCE: Duration = Duration::from_secs(30);
/// Who we are for rclone. The password matters.
pub const USER: &str = "ferro";

/// A command that heeds nothing but what this program says. Otherwise a setting that
/// somebody has for the use of rclone in a terminal, such as only to pretend to copy,
/// would count here too.
fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    let is_setting = |name: &OsStr| {
        let name = name.to_string_lossy().to_ascii_uppercase();
        let proxies = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];
        name.starts_with("RCLONE_") || proxies.contains(&&*name)
    };
    for (name, _) in env::vars_os().filter(|(name, _)| is_setting(name)) {
        command.env_remove(name);
    }
    // This name means that the settings are only in memory.
    command.env("RCLONE_CONFIG", "/notfound");
    // Some services want to know the size of a file first, so rclone keeps a copy.
    ferro_plugin::temporary::lend(&mut command);
    #[cfg(unix)]
    {
        use rustix::process::{Signal, getppid, set_parent_process_death_signal, setsid};
        use std::os::unix::process::CommandExt;
        let parent = rustix::process::getpid();
        let prepare = move || {
            // It has nothing to do with the terminal that this program was started from.
            setsid()?;
            #[cfg(target_os = "linux")]
            set_parent_process_death_signal(Some(Signal::TERM))?;
            // This program may have ended before that.
            match getppid() == Some(parent) {
                true => Ok(()),
                false => Err(std::io::ErrorKind::NotFound.into()),
            }
        };
        // SAFETY: between fork and exec, this makes system calls and nothing else.
        unsafe { command.pre_exec(prepare) };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What rclone says about itself, or nothing if it does not even start.
pub fn about(program: &Path) -> String {
    let output = command(program)
        .arg("version")
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
        Err(error) => {
            log::warn!("cannot start {}: {error}", program.display());
            String::new()
        }
    }
}

/// An rclone that waits for orders at an address of this computer. It ends when this is
/// dropped, and when this program ends for whatever reason.
pub struct Program {
    child: Child,
    /// Such as `http://127.0.0.1:45678/`.
    pub address: String,
    /// Nobody else knows it.
    pub password: String,
    #[cfg(windows)]
    _job: job::Job,
}

enum News {
    Started(Child),
    Line(String),
}

impl Program {
    /// `proxy` is the address of the proxy server, and may be empty.
    pub fn start(program: &Path, proxy: &str) -> Result<Self> {
        let password = random_letters()?;
        let mut command = command(program);
        command
            .args(["rcd", "--rc-addr", "127.0.0.1:0", "--rc-serve"])
            // Every user of this computer can read what is in the command line.
            .env("RCLONE_RC_USER", USER)
            .env("RCLONE_RC_PASS", &password)
            // Files go to Dropbox one by one, so that each is there when rclone says so.
            .env("RCLONE_DROPBOX_BATCH_MODE", "off")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if !proxy.is_empty() {
            // The names are looked up by the proxy server for this one as well.
            let proxy = proxy.replacen("socks5h://", "socks5://", 1);
            command.env("HTTP_PROXY", &proxy).env("HTTPS_PROXY", proxy);
        }
        let failed = |reason: String| {
            let text = format!("cannot start {}: {reason}", program.display());
            VfsError::other(text)
        };
        let (sender, news) = channel();
        // Linux ends rclone when this thread does, so it has to stay as long as rclone.
        let work = move || {
            let mut child = match command.spawn() {
                Ok(child) => child,
                Err(error) => {
                    let _ = sender.send(News::Line(error.to_string()));
                    return;
                }
            };
            let stderr = child.stderr.take();
            let _ = sender.send(News::Started(child));
            let mut sender = Some(sender);
            let Some(stderr) = stderr else { return };
            let mut lines = BufReader::new(stderr);
            let mut line = Vec::new();
            while lines.read_until(b'\n', &mut line).is_ok_and(|len| len > 0) {
                let text = String::from_utf8_lossy(&line).trim_end().to_owned();
                line.clear();
                log::debug!("rclone: {text}");
                if sender
                    .as_ref()
                    .is_some_and(|sender| sender.send(News::Line(text)).is_err())
                {
                    sender = None;
                }
            }
        };
        let thread = thread::Builder::new().name("rclone".into());
        thread.spawn(work)?;

        let until = Instant::now() + PATIENCE;
        let mut started = None;
        let mut last = "it has ended".to_owned();
        loop {
            match news.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(News::Started(child)) => {
                    #[cfg(windows)]
                    let (job, child) = job::Job::with(child)?;
                    started = Some(Self {
                        #[cfg(windows)]
                        _job: job,
                        child,
                        address: String::new(),
                        password: password.clone(),
                    });
                }
                Ok(News::Line(line)) => {
                    let address = line.split("Serving remote control on ").nth(1);
                    match (address, started.take()) {
                        (Some(address), Some(mut started)) => {
                            started.address = address.trim().to_owned();
                            return Ok(started);
                        }
                        (_, program) => started = program,
                    }
                    if !line.is_empty() {
                        last = line;
                    }
                }
                Err(RecvTimeoutError::Timeout) => return Err(ErrorKind::Timeout.into()),
                Err(RecvTimeoutError::Disconnected) => return Err(failed(last)),
            }
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // There is nothing that it would have to finish.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(windows)]
mod job {
    use std::{
        io,
        mem::size_of,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::Child,
        ptr::null,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// Windows ends what is in it when nobody has it open anymore, also after a crash.
    pub struct Job(#[allow(dead_code)] OwnedHandle);

    impl Job {
        pub fn with(mut child: Child) -> io::Result<(Self, Child)> {
            match Self::new(&child) {
                Ok(job) => Ok((job, child)),
                Err(error) => {
                    let _ = child.kill();
                    Err(error)
                }
            }
        }

        fn new(child: &Child) -> io::Result<Self> {
            // SAFETY: both may be null, and zero is valid for every field of the limits. The
            // handles are open, and the size belongs to the limits.
            unsafe {
                let job = CreateJobObjectW(null(), null());
                if job.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let owned = OwnedHandle::from_raw_handle(job);
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
                let kind = JobObjectExtendedLimitInformation;
                if SetInformationJobObject(job, kind, (&raw const limits).cast(), size) == 0
                    || AssignProcessToJobObject(job, child.as_raw_handle()) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(Self(owned))
            }
        }
    }
}
