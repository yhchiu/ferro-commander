//! Contents of files on their way to the service.
//!
//! rclone fetches a file from an address. That is one of this program, which hands out
//! one file to one visitor.

use crate::remote::{ACCOUNT, ENDLESS, Remote};
use ferro_net::browser::random_letters;
use ferro_plugin::vfs::{ErrorKind, Result, VfsError, WriteStream};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    select,
    task::JoinHandle,
    time::timeout,
};

/// How much of a file is collected before rclone learns about it. rclone would take the
/// first 100 KiB of a file for all of it if nobody said how long it is and the rest did
/// not come, so shorter ones have to be complete.
const BEGINNING: usize = 1 << 20;
/// How long a visitor may take to say what it wants, and rclone to give up.
const PATIENCE: Duration = Duration::from_secs(10);

/// A file that appears once everything has arrived.
pub struct Writer {
    remote: Arc<Remote>,
    target: String,
    /// Whether nothing may be there yet.
    is_new: bool,
    /// How long the file should be.
    size: Option<u64>,
    modified: Option<SystemTime>,
    beginning: Vec<u8>,
    sending: Option<Sending>,
}

struct Sending {
    line: TcpStream,
    /// How much has to come. `None` if nobody knows.
    left: Option<u64>,
    copying: JoinHandle<Result<Value>>,
}

impl Writer {
    pub fn new(
        remote: Arc<Remote>,
        target: String,
        is_new: bool,
        size: Option<u64>,
        modified: Option<i64>,
    ) -> Self {
        let modified = modified.and_then(|modified| u64::try_from(modified).ok());
        Self {
            remote,
            target,
            is_new,
            size,
            modified: modified.map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms)),
            beginning: Vec::with_capacity(size.unwrap_or(0).min(BEGINNING as u64) as usize),
            sending: None,
        }
    }

    /// Lets rclone fetch the file.
    fn begin(&mut self, size: Option<u64>) -> Result<&mut Sending> {
        let remote = self.remote.clone();
        let http = remote.http.clone();
        let path = format!("/{}", random_letters()?);
        let modified = self.modified.map(httpdate::fmt_http_date);
        let sending = http.wait(async {
            let server = TcpListener::bind("127.0.0.1:0").await?;
            let order = json!({
                "fs": ACCOUNT,
                "remote": self.target,
                "url": format!("http://{}{path}", server.local_addr()?),
                "noClobber": self.is_new,
            });
            let copy = async move {
                remote
                    .order_within("operations/copyurl", order, ENDLESS)
                    .await
            };
            let mut copying = http.spawn(copy);
            let mut line = select! {
                line = visitor(&server, &path) => line?,
                // It has found out something before.
                result = &mut copying => return Err(failure(result.map_err(io::Error::from)?)),
            };
            let mut head = "HTTP/1.1 200 OK\r\nConnection: close\r\n".to_owned();
            head += &match size {
                Some(size) => format!("Content-Length: {size}\r\n"),
                None => "Transfer-Encoding: chunked\r\n".to_owned(),
            };
            if let Some(modified) = modified {
                head += &format!("Last-Modified: {modified}\r\n");
            }
            head += "\r\n";
            let mut sending = Sending {
                line: {
                    line.set_nodelay(true)?;
                    line.write_all(head.as_bytes()).await?;
                    line
                },
                left: size,
                copying,
            };
            let beginning = std::mem::take(&mut self.beginning);
            sending.send(&beginning).await?;
            Ok(sending)
        })?;
        Ok(self.sending.insert(sending))
    }
}

fn failure(result: Result<Value>) -> VfsError {
    let unexpected = || VfsError::other("rclone did not fetch the file");
    result.err().unwrap_or_else(unexpected)
}

/// Waits for somebody who knows the path, and turns away everybody else.
async fn visitor(server: &TcpListener, path: &str) -> io::Result<TcpStream> {
    let expected = format!("GET {path} HTTP/1.1\r\n");
    loop {
        let (mut line, _) = server.accept().await?;
        let mut asked = Vec::new();
        let ask = async {
            while !asked.ends_with(b"\r\n\r\n") && asked.len() < 16 << 10 {
                asked.push(line.read_u8().await?);
            }
            io::Result::Ok(())
        };
        if let Ok(Ok(())) = timeout(PATIENCE, ask).await
            && asked.starts_with(expected.as_bytes())
        {
            return Ok(line);
        }
        let answer = b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
        let _ = timeout(PATIENCE, line.write_all(answer)).await;
    }
}

impl Sending {
    async fn send(&mut self, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if let Some(left) = &mut self.left {
            let rest = left.checked_sub(data.len() as u64);
            let longer = || VfsError::other("the file has become longer while it was copied");
            *left = rest.ok_or_else(longer)?;
        }
        match self.write(data).await {
            Ok(()) => Ok(()),
            // rclone knows better.
            Err(error) => Err(self.result().await.err().unwrap_or(error.into())),
        }
    }

    async fn write(&mut self, data: &[u8]) -> io::Result<()> {
        if self.left.is_some() {
            return self.line.write_all(data).await;
        }
        let length = format!("{:x}\r\n", data.len());
        self.line.write_all(length.as_bytes()).await?;
        self.line.write_all(data).await?;
        self.line.write_all(b"\r\n").await
    }

    async fn result(&mut self) -> Result<()> {
        let result = (&mut self.copying).await;
        result
            .map_err(|error| VfsError::other(error.to_string()))?
            .map(drop)
    }

    async fn finish(mut self) -> Result<()> {
        match self.left {
            Some(0) => {}
            Some(_) => {
                self.give_up().await;
                let text = "the file has become shorter while it was copied";
                return Err(VfsError::other(text));
            }
            None => {
                let _ = self.line.write_all(b"0\r\n\r\n").await;
            }
        }
        let _ = self.line.shutdown().await;
        self.result().await
    }

    /// Leaves the file as it was.
    async fn give_up(self) {
        let Self {
            line, mut copying, ..
        } = self;
        drop(line);
        // rclone notices by itself. The next one to look must not find it at work.
        if timeout(PATIENCE, &mut copying).await.is_err() {
            copying.abort();
        }
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.sending.is_none() {
            if self.beginning.len() + data.len() <= BEGINNING {
                self.beginning.extend_from_slice(data);
                return Ok(data.len());
            }
            // Some files say that they are empty, and are not.
            let known = (self.beginning.len() + data.len()) as u64;
            self.begin(self.size.filter(|size| *size >= known))?;
        }
        if let Some(sending) = &mut self.sending {
            self.remote.http.wait(sending.send(data))?;
        }
        Ok(data.len())
    }

    /// Nothing to do: `finish` waits for the rest.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if self.sending.is_none() {
            self.begin(Some(self.beginning.len() as u64))?;
        }
        let sending = self.sending.take().ok_or(ErrorKind::Other)?;
        self.remote.http.wait(sending.finish())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(sending) = self.sending.take() {
            self.remote.http.wait(sending.give_up());
        }
    }
}
