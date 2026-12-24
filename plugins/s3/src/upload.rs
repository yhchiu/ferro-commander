//! Contents of files on their way to the server.

use crate::{
    client::{Client, Place, Refusal},
    objects::Limits,
};
use bytes::Bytes;
use ferro_plugin::vfs::{Result, VfsError, WriteStream};
use std::{
    io::{self, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};

/// Parts that are sent at the same time, and how much memory they can take.
const TOGETHER: u64 = 4;
const MEMORY: u64 = 64 << 20;
/// How long giving up can take.
const PATIENCE: Duration = Duration::from_secs(10);

/// Sends a small file at once, and a large one in parts. Either way it appears when
/// everything has arrived.
pub struct Writer {
    client: Arc<Client>,
    place: Place,
    headers: Vec<(String, String)>,
    /// What to say in the end so that no other file is replaced.
    condition: Vec<(String, String)>,
    /// The next part.
    block: Vec<u8>,
    part: usize,
    together: usize,
    /// The number of the upload, once there is one.
    upload: Option<String>,
    sending: JoinSet<Result<(usize, String), Refusal>>,
    /// What stands for the parts, in their order. Empty as long as one is on its way.
    tags: Vec<String>,
}

impl Writer {
    pub fn new(
        client: Arc<Client>,
        place: Place,
        headers: Vec<(String, String)>,
        is_new: bool,
        size: Option<u64>,
        limits: &Limits,
    ) -> Self {
        let part = limits.part_of(size);
        let condition = is_new.then(|| ("if-none-match".to_owned(), "*".to_owned()));
        Self {
            client,
            place,
            headers,
            condition: condition.into_iter().collect(),
            block: Vec::with_capacity(size.unwrap_or(0).min(part) as usize),
            part: part as usize,
            together: (MEMORY / part).clamp(1, TOGETHER) as usize,
            upload: None,
            sending: JoinSet::new(),
            tags: Vec::new(),
        }
    }

    /// Waits until fewer parts than that are on their way.
    async fn wait_for(&mut self, fewer_than: usize) -> Result<()> {
        while self.sending.len() >= fewer_than
            && let Some(sent) = self.sending.join_next().await
        {
            let sent = sent.map_err(|error| VfsError::other(error.to_string()))?;
            let (index, tag) = sent?;
            self.tags[index] = tag;
        }
        Ok(())
    }

    /// Sends what was collected as the next part.
    fn send(&mut self) -> Result<()> {
        let client = self.client.clone();
        let http = client.http.clone();
        let body = Bytes::from(std::mem::take(&mut self.block));
        http.wait(async {
            let upload = match &self.upload {
                Some(upload) => upload.clone(),
                None => {
                    let upload = client.begin(&self.place, &self.headers).await?;
                    self.upload.insert(upload).clone()
                }
            };
            self.wait_for(self.together).await?;
            let (index, place) = (self.tags.len(), self.place.clone());
            self.tags.push(String::new());
            self.sending.spawn(async move {
                let tag = client.part(&place, &upload, index + 1, body).await?;
                Ok((index, tag))
            });
            Ok(())
        })
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // Nobody knows whether a full part is the last one until there is more.
        if self.block.len() == self.part && !data.is_empty() {
            self.send()?;
            self.block.reserve_exact(self.part);
        }
        let len = data.len().min(self.part - self.block.len());
        self.block.extend_from_slice(&data[..len]);
        Ok(len)
    }

    /// Nothing to do: `finish` sends the rest.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        let (client, http) = (self.client.clone(), self.client.http.clone());
        if self.upload.is_none() {
            let body = Bytes::from(std::mem::take(&mut self.block));
            let put = client.put(&self.place, body, &self.headers, &self.condition);
            return Ok(http.wait(put)?);
        }
        self.send()?;
        http.wait(async {
            self.wait_for(1).await?;
            let upload = self.upload.clone().unwrap_or_default();
            let end = client.complete(&self.place, &upload, &self.tags, &self.condition);
            end.await?;
            self.upload = None;
            Ok(())
        })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(upload) = self.upload.take() {
            let client = self.client.clone();
            let end = async {
                // A part that arrives after the end would stay.
                self.sending.shutdown().await;
                client.abort(&self.place, &upload).await;
            };
            let _ = client.http.wait(async { timeout(PATIENCE, end).await });
        }
    }
}
