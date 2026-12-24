//! What a server can do with objects.

use crate::{
    client::{Call, Client, Place, Refusal},
    xml::{self, Object, Page},
};
use bytes::Bytes;
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use reqwest::{
    Method,
    header::{CONTENT_LENGTH, ETAG, HeaderMap, LAST_MODIFIED},
};
use std::time::{Duration, UNIX_EPOCH};

/// How long a server may take to copy something, or to put parts together.
const LONG: Duration = Duration::from_secs(60 * 60);
/// More parts than this are not possible, with some to spare.
const MAX_PARTS: u64 = 9_000;
const MIB: u64 = 1 << 20;

/// Sizes in bytes. Only tests need others.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Files are sent in parts of at least this size, or at once if they are smaller.
    pub part: u64,
    /// The size of parts if nobody knows how large the file will be.
    pub blind_part: u64,
    /// The largest file that the server can copy at once.
    pub copy: u64,
    /// The size of parts for copies of larger ones.
    pub copied_part: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            part: 8 * MIB,
            blind_part: 16 * MIB,
            copy: 5 << 30,
            copied_part: 512 * MIB,
        }
    }
}

impl Limits {
    /// The size of all parts of a file but the last one, which some servers want to be
    /// the same.
    pub fn part_of(&self, size: Option<u64>) -> u64 {
        match size {
            None => self.blind_part,
            Some(size) => self
                .part
                .max(size.div_ceil(MAX_PARTS).next_multiple_of(MIB)),
        }
    }
}

/// What there is to know about an object without its contents.
#[derive(Debug, Default)]
pub struct Head {
    pub size: u64,
    pub modified: Option<i64>,
    /// Those that describe it, with names in small letters.
    pub headers: Vec<(String, String)>,
}

/// The kind of storage that an object is in, which decides what it costs. Not there if
/// it is the usual one.
const CLASS: &str = "x-amz-storage-class";

impl Head {
    fn read(headers: &HeaderMap) -> Self {
        let text = |name: &str| headers.get(name)?.to_str().ok();
        let modified = text(LAST_MODIFIED.as_str());
        let modified = modified.and_then(|date| httpdate::parse_http_date(date).ok());
        let modified = modified.and_then(|date| date.duration_since(UNIX_EPOCH).ok());
        let describes = |name: &str| {
            let names = [
                "cache-control",
                "content-disposition",
                "content-encoding",
                "content-language",
                "content-type",
                "expires",
            ];
            names.contains(&name) || name == CLASS || name.starts_with("x-amz-meta-")
        };
        let kept = headers.iter().filter(|(name, _)| describes(name.as_str()));
        let kept = kept.filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        });
        Self {
            size: text(CONTENT_LENGTH.as_str())
                .and_then(|size| size.parse().ok())
                .unwrap_or(0),
            modified: modified.map(|time| time.as_millis() as i64),
            headers: kept.collect(),
        }
    }

    fn header(&self, name: &str) -> &str {
        let found = self.headers.iter().find(|(known, _)| known == name);
        found.map_or("", |(_, value)| value)
    }

    /// Empty if it is not known.
    pub fn content_type(&self) -> &str {
        self.header("content-type")
    }

    pub fn into_object(self, key: &str) -> Object {
        Object {
            key: key.to_owned(),
            size: self.size,
            modified: self.modified,
            class: self.header(CLASS).to_owned(),
        }
    }
}

impl Client {
    /// `None` if there is no such object. For a bucket this only says whether it is there.
    pub async fn head(&self, place: &Place) -> Result<Option<Head>> {
        match self.send(&Call::new(Method::HEAD, place)).await {
            Ok(response) => Ok(Some(Head::read(response.headers()))),
            Err(refusal) if refusal.error.kind == ErrorKind::NotFound => Ok(None),
            Err(refusal) => Err(refusal.into()),
        }
    }

    /// Objects whose keys begin with the one of `start`. If `is_deep` is false, only up
    /// to the next slash. `next` is where the last page ended.
    pub async fn page(
        &self,
        start: &Place,
        is_deep: bool,
        limit: Option<u32>,
        next: Option<&str>,
    ) -> Result<Page, Refusal> {
        let bucket = Place {
            bucket: start.bucket.clone(),
            key: String::new(),
        };
        let mut call = Call::new(Method::GET, &bucket)
            .query("list-type", "2")
            .query("encoding-type", "url")
            .query("prefix", &start.key);
        if !is_deep {
            call = call.query("delimiter", "/");
        }
        if let Some(limit) = limit {
            call = call.query("max-keys", limit.to_string());
        }
        if let Some(next) = next {
            call = call.query("continuation-token", next);
        }
        Ok(xml::page(&self.text(&call).await?)?)
    }

    /// Everything that begins with the key of `start`.
    pub async fn all(&self, start: &Place, is_deep: bool) -> Result<Page, Refusal> {
        let mut all = self.page(start, is_deep, None, None).await?;
        while let Some(next) = all.next.take() {
            let page = self.page(start, is_deep, None, Some(&next)).await?;
            all.files.extend(page.files);
            all.folders.extend(page.folders);
            all.next = page.next;
        }
        Ok(all)
    }

    pub async fn buckets(&self) -> Result<Vec<(String, Option<i64>)>, Refusal> {
        let call = Call::new(Method::GET, &Place::default());
        Ok(xml::buckets(&self.text(&call).await?)?)
    }

    /// Creates an object. `condition` are headers that say when not to do it.
    pub async fn put(
        &self,
        place: &Place,
        body: Bytes,
        headers: &[(String, String)],
        condition: &[(String, String)],
    ) -> Result<(), Refusal> {
        let call = Call::new(Method::PUT, place).headers(headers).body(body);
        if condition.is_empty() {
            return self.send(&call.persistent()).await.map(drop);
        }
        // The second try would find the object of the first one.
        self.on_condition(call, condition).await
    }

    async fn on_condition(
        &self,
        call: Call,
        condition: &[(String, String)],
    ) -> Result<(), Refusal> {
        let result = self.text(&call.clone().headers(condition)).await;
        match result {
            // Not every server knows conditions.
            Err(refusal) if refusal.status == 501 && !condition.is_empty() => {
                self.text(&call).await.map(drop)
            }
            result => result.map(drop),
        }
    }

    pub async fn delete(&self, place: &Place) -> Result<(), Refusal> {
        self.send(&Call::new(Method::DELETE, place).persistent())
            .await
            .map(drop)
    }

    /// Lets the server copy an object, with everything that describes it. `bucket` is
    /// where it is.
    pub async fn copy(
        &self,
        bucket: &str,
        object: &Object,
        to: &Place,
        limits: &Limits,
    ) -> Result<(), Refusal> {
        let from = Place {
            bucket: bucket.to_owned(),
            key: object.key.clone(),
        };
        if object.size > limits.copy {
            return self.copy_in_parts(&from, to, object.size, limits).await;
        }
        let mut call = Call::new(Method::PUT, to)
            .header("x-amz-copy-source", source(&from))
            .patience(LONG);
        if !object.class.is_empty() {
            call = call.header(CLASS, &*object.class);
        }
        self.text(&call).await.map(drop)
    }

    async fn copy_in_parts(
        &self,
        from: &Place,
        to: &Place,
        size: u64,
        limits: &Limits,
    ) -> Result<(), Refusal> {
        let head = self.head(from).await?.ok_or(ErrorKind::NotFound);
        let head = head.map_err(VfsError::from)?;
        let upload = self.begin(to, &head.headers).await?;
        let least = size.div_ceil(MAX_PARTS).next_multiple_of(MIB);
        let part = limits.copied_part.max(least);
        let copy = |index: u64| {
            let (begin, id) = (index * part, &upload);
            let end = size.min(begin + part) - 1;
            let call = Call::new(Method::PUT, to)
                .query("partNumber", (index + 1).to_string())
                .query("uploadId", id)
                .header("x-amz-copy-source", source(from))
                .header("x-amz-copy-source-range", format!("bytes={begin}-{end}"))
                .patience(LONG);
            async move {
                let answer = self.text(&call).await?;
                let missing = || VfsError::other("the server has not copied a part");
                xml::copied(&answer).ok_or_else(|| Refusal::from(missing()))
            }
        };
        let parts = stream::iter((0..size.div_ceil(part)).map(copy)).buffered(4);
        let result = match parts.try_collect::<Vec<_>>().await {
            Ok(tags) => self.complete(to, &upload, &tags, &[]).await,
            Err(refusal) => Err(refusal),
        };
        if result.is_err() {
            self.abort(to, &upload).await;
        }
        result
    }

    /// Begins an object that comes in parts. Returns the number of the upload.
    pub async fn begin(
        &self,
        place: &Place,
        headers: &[(String, String)],
    ) -> Result<String, Refusal> {
        let call = Call::new(Method::POST, place).query("uploads", "");
        Ok(xml::upload_id(&self.text(&call.headers(headers)).await?)?)
    }

    /// Sends one part. They are counted from 1. Returns what stands for it.
    pub async fn part(
        &self,
        place: &Place,
        upload: &str,
        number: usize,
        body: Bytes,
    ) -> Result<String, Refusal> {
        let call = Call::new(Method::PUT, place)
            .query("partNumber", number.to_string())
            .query("uploadId", upload)
            .body(body)
            .persistent();
        let response = self.send(&call).await?;
        let tag = response
            .headers()
            .get(ETAG)
            .and_then(|tag| tag.to_str().ok());
        let missing = || VfsError::other("the server does not say what it got");
        Ok(tag.ok_or_else(missing)?.to_owned())
    }

    /// Makes an object of the parts. `condition` are headers that say when not to.
    pub async fn complete(
        &self,
        place: &Place,
        upload: &str,
        tags: &[String],
        condition: &[(String, String)],
    ) -> Result<(), Refusal> {
        let call = Call::new(Method::POST, place)
            .query("uploadId", upload)
            .body(xml::parts(tags).into())
            .patience(LONG);
        self.on_condition(call, condition).await
    }

    /// Gives up an upload, so that nobody has to pay for its parts.
    pub async fn abort(&self, place: &Place, upload: &str) {
        let call = Call::new(Method::DELETE, place).query("uploadId", upload);
        if let Err(refusal) = self.send(&call).await {
            log::info!("an upload is left over: {}", refusal.error);
        }
    }
}

fn source(place: &Place) -> String {
    let bucket = crate::sign::encode_value(&place.bucket);
    format!("/{bucket}/{}", crate::sign::encode(&place.key))
}
