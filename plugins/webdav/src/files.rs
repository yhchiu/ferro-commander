//! Contents of files.

use crate::session::{Session, refusal};
use bytes::Bytes;
use ferro_plugin::vfs::{ErrorKind, Result, VfsError, WriteStream};
use futures_util::stream;
use reqwest::{Body, RequestBuilder, Response, header::CONTENT_LENGTH};
use std::{
    io::{self, Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};

/// How long a server may pause within a file.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long it may take to put a complete file into its place.
const LONG: Duration = Duration::from_secs(24 * 60 * 60);
/// Bytes to collect before they are sent.
const BLOCK: usize = 256 << 10;

pub struct Reader {
    session: Arc<Session>,
    response: Response,
    block: Bytes,
    /// Bytes that nobody asked for.
    skip: u64,
}

impl Reader {
    pub fn new(session: Arc<Session>, response: Response, skip: u64) -> Self {
        Self {
            session,
            response,
            block: Bytes::new(),
            skip,
        }
    }

    fn fetch(&mut self) -> Result<bool> {
        let next = async { timeout(PATIENCE, self.response.chunk()).await };
        let next = self.session.wait(next).map_err(|_| ErrorKind::Timeout)?;
        let next = next.map_err(|error| self.session.explain(error))?;
        self.block = next.unwrap_or_default();
        Ok(!self.block.is_empty())
    }
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        while self.block.is_empty() {
            if data.is_empty() || !self.fetch()? {
                return Ok(0);
            }
            let skipped = self.skip.min(self.block.len() as u64);
            drop(self.block.split_to(skipped as usize));
            self.skip -= skipped;
        }
        let len = data.len().min(self.block.len());
        data[..len].copy_from_slice(&self.block.split_to(len));
        Ok(len)
    }
}

/// Feeds a request that runs at the same time.
pub struct Writer {
    session: Arc<Session>,
    sender: Option<mpsc::Sender<io::Result<Bytes>>>,
    upload: Option<JoinHandle<Result<()>>>,
    block: Vec<u8>,
}

impl Writer {
    /// `size` is told to the server, if it is known.
    pub fn new(session: Arc<Session>, request: RequestBuilder, size: Option<u64>) -> Self {
        let (sender, receiver) = mpsc::channel(4);
        let blocks = stream::unfold(receiver, async |mut receiver| {
            let block = receiver.recv().await?;
            Some((block, receiver))
        });
        let mut request = request.body(Body::wrap_stream(blocks));
        if let Some(size) = size {
            request = request.header(CONTENT_LENGTH, size);
        }
        let work = {
            let session = session.clone();
            async move {
                let response = session.send_once(request, LONG).await?;
                if response.status().is_success() {
                    Ok(())
                } else {
                    Err(refusal(response).await)
                }
            }
        };
        Self {
            upload: Some(session.spawn(work)),
            session,
            sender: Some(sender),
            block: Vec::new(),
        }
    }

    fn send(&mut self) -> Result<()> {
        let block = Bytes::from(std::mem::take(&mut self.block));
        let sender = self.sender.as_ref();
        let sent = sender.map(|sender| self.session.wait(sender.send(Ok(block))));
        match sent {
            Some(Ok(())) => Ok(()),
            // The request has ended early.
            _ => Err(self.end().err().unwrap_or_else(|| {
                VfsError::new(ErrorKind::ConnectionFailed, "the server stopped listening")
            })),
        }
    }

    /// Waits for the answer.
    fn end(&mut self) -> Result<()> {
        self.sender = None;
        let Some(upload) = self.upload.take() else {
            return Err(ErrorKind::ConnectionFailed.into());
        };
        let result = self.session.wait(upload);
        result.unwrap_or_else(|error| Err(VfsError::other(error.to_string())))
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.block.extend_from_slice(data);
        if self.block.len() >= BLOCK {
            self.send()?;
        }
        Ok(data.len())
    }

    /// Nothing to do: `finish` sends the rest.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if !self.block.is_empty() {
            self.send()?;
        }
        self.end()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(upload) = self.upload.take() {
            // Half a file must not look like a whole one. Breaking off tells the server.
            if let Some(sender) = self.sender.take() {
                let _ = sender.try_send(Err(io::ErrorKind::ConnectionAborted.into()));
            }
            upload.abort();
            let _ = self.session.wait(upload);
        }
    }
}
