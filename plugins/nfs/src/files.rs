//! Contents of files.

use crate::session::{Session, Tree};
use bytes::Bytes;
use ferro_plugin::vfs::{Result, VfsError, WriteStream};
use futures_util::future::join_all;
use nfs_rs::OpenFile;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

/// Requests that are on their way at the same time, to make up for slow answers.
const AT_ONCE: usize = 8;
/// Bytes per request, if the server allows as many.
const LARGEST: u32 = 1 << 20;
/// Whoever begins in the middle of a file often needs no more than this.
const FIRST: u32 = 64 << 10;

/// A file that is closed on the server in the end.
struct Open {
    session: Arc<Session>,
    tree: Tree,
    /// `None` once it is closed.
    file: Option<OpenFile>,
    handle: Bytes,
    offset: u64,
}

impl Open {
    fn new(session: Arc<Session>, tree: Tree, file: OpenFile, offset: u64) -> Self {
        Self {
            handle: file.object.fh.clone(),
            session,
            tree,
            file: Some(file),
            offset,
        }
    }

    fn explain(&self, error: nfs_rs::NfsError) -> VfsError {
        let failure = self.session.explain(error);
        if failure.kind == ferro_plugin::vfs::ErrorKind::ConnectionFailed {
            self.session.forget(&self.tree);
        }
        failure
    }

    fn close(&mut self) -> Result<()> {
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        let result = self.session.wait(self.tree.close_stateful(file));
        result.map_err(|error| self.explain(error))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let close = self.tree.close_stateful(file);
            let close = async { timeout(Duration::from_secs(1), close).await };
            let _ = self.session.wait(close);
        }
    }
}

pub struct Reader {
    open: Open,
    blocks: VecDeque<Bytes>,
    /// How many blocks to ask for the next time, and how large they may be.
    at_once: usize,
    largest: u32,
}

impl Reader {
    pub fn new(session: Arc<Session>, tree: Tree, file: OpenFile, offset: u64) -> Self {
        Self {
            open: Open::new(session, tree, file, offset),
            blocks: VecDeque::new(),
            // Most files are small.
            at_once: 1,
            largest: if offset > 0 { FIRST } else { LARGEST },
        }
    }

    fn fetch(&mut self) -> Result<()> {
        let Open {
            tree,
            handle,
            offset,
            ..
        } = &self.open;
        let size = tree.get_max_read_size().clamp(1, self.largest);
        let requests = (0..self.at_once as u64)
            .map(|index| tree.read(handle.clone(), offset + index * u64::from(size), size));
        let answers = self.open.session.wait(join_all(requests));
        // Somebody who only wants to see a little does not have to wait for more.
        match self.largest < LARGEST {
            true => self.largest = (self.largest * 4).min(LARGEST),
            false => self.at_once = AT_ONCE,
        }
        for answer in answers {
            let block = match answer {
                Ok(block) => block,
                // What came before is good. The next round tells about the rest.
                Err(_) if !self.blocks.is_empty() => break,
                Err(error) => return Err(self.open.explain(error)),
            };
            let is_short = block.len() < size as usize;
            self.open.offset += block.len() as u64;
            if !block.is_empty() {
                self.blocks.push_back(block);
            }
            // The others do not follow it, unless the file ends here.
            if is_short {
                break;
            }
        }
        Ok(())
    }
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.blocks.is_empty() && !data.is_empty() {
            self.fetch()?;
        }
        let Some(block) = self.blocks.front_mut() else {
            return Ok(0);
        };
        let len = data.len().min(block.len());
        data[..len].copy_from_slice(&block.split_to(len));
        if block.is_empty() {
            self.blocks.pop_front();
        }
        Ok(len)
    }
}

pub struct Writer {
    open: Open,
    /// What was not sent yet.
    block: Vec<u8>,
}

impl Writer {
    pub fn new(session: Arc<Session>, tree: Tree, file: OpenFile, offset: u64) -> Self {
        Self {
            open: Open::new(session, tree, file, offset),
            block: Vec::new(),
        }
    }

    /// Bytes to collect. The library sends them with several requests at once, and
    /// makes sure that they are stored.
    fn limit(&self) -> usize {
        AT_ONCE * self.open.tree.get_max_write_size().clamp(1, LARGEST) as usize
    }

    fn send(&mut self) -> Result<()> {
        let block = Bytes::from(std::mem::take(&mut self.block));
        let Open {
            tree,
            handle,
            offset,
            session,
            ..
        } = &self.open;
        let len = block.len() as u64;
        let sent = nfs_rs::write_all(&**tree, handle.clone(), *offset, block);
        session
            .wait(sent)
            .map_err(|error| self.open.explain(error))?;
        self.open.offset += len;
        Ok(())
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let len = data.len().min(self.limit() - self.block.len());
        self.block.extend_from_slice(&data[..len]);
        if self.block.len() == self.limit() {
            self.send()?;
        }
        Ok(len)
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
        self.open.close()
    }
}
