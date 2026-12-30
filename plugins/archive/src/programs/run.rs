//! Programs that run in the background.

use ferro_plugin::{
    temporary,
    vfs::{Result, VfsError},
};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};
use tempfile::{NamedTempFile, TempPath};

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    // Everything is in English and UTF-8 this way, and so are the times in UTC, at least
    // on Linux.
    command.env("LC_ALL", "C.UTF-8").env("TZ", "UTC");
    temporary::lend(&mut command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Otherwise they would ask for passwords in the terminal that this program was
        // started from, and never go on.
        let detach = || Ok(rustix::process::setsid().map(drop)?);
        // SAFETY: between fork and exec, this makes one system call and nothing else.
        unsafe { command.pre_exec(detach) };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What a program writes, or nothing if it does not even start.
pub fn output(program: &Path, arguments: &[&str]) -> String {
    let output = command(program)
        .args(arguments)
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

/// A program that writes data for this one. It ends when nobody wants them anymore.
pub struct Process {
    child: Child,
    output: ChildStdout,
    /// Its complaints. They go to a file because everything that was written before
    /// certain data is there when the data arrive.
    complaints: File,
    /// The last line, if it is not complete yet.
    line: Vec<u8>,
    /// The names of what is wanted. The program needs the file as long as it runs.
    _names: Option<TempPath>,
}

impl Process {
    /// Gives a program what it wants to know from the keyboard.
    pub fn start<A: AsRef<OsStr>>(
        program: &Path,
        arguments: impl IntoIterator<Item = A>,
        typed: Option<&str>,
        names: Option<TempPath>,
    ) -> Result<Self> {
        let complaints = NamedTempFile::new_in(temporary::room().folder()?)?;
        let mut child = command(program)
            .args(arguments)
            .stdin(match typed {
                Some(_) => Stdio::piped(),
                None => Stdio::null(),
            })
            .stdout(Stdio::piped())
            .stderr(complaints.reopen()?)
            .spawn()
            .map_err(|error| {
                let text = format!("cannot start {}: {error}", program.display());
                VfsError::other(text)
            })?;
        if let (Some(typed), Some(mut stdin)) = (typed, child.stdin.take()) {
            // It may have ended without asking.
            let _ = stdin.write_all(format!("{typed}\n").as_bytes());
        }
        let output = child.stdout.take();
        Ok(Self {
            output: output.ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?,
            child,
            complaints: complaints.reopen()?,
            line: Vec::new(),
            _names: names,
        })
    }

    /// The lines that came since the last time. Some programs begin a new line only when
    /// there is more to say, so `is_whole` decides whether the last one is complete.
    pub fn complaints(&mut self, is_whole: impl FnOnce(&str) -> bool) -> Vec<String> {
        let start = self.line.len();
        if let Err(error) = self.complaints.read_to_end(&mut self.line) {
            log::warn!("cannot read what a program complains about: {error}");
        }
        if self.line.len() == start {
            return Vec::new();
        }
        let end = self.line.iter().rposition(|byte| *byte == b'\n');
        let rest = self.line.split_off(end.map_or(0, |end| end + 1));
        let mut lines = std::mem::replace(&mut self.line, rest);
        if !self.line.is_empty() && is_whole(&String::from_utf8_lossy(&self.line)) {
            lines.append(&mut self.line);
        }
        lines_of(&lines)
    }

    /// Waits for the end when there is no more output, and returns the last complaints.
    pub fn end(&mut self) -> Vec<String> {
        let _ = self.child.wait();
        self.complaints(|_| true)
    }
}

fn lines_of(text: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(text);
    let lines = text.lines().map(str::trim_end);
    lines
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Read for Process {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.output.read(data)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
