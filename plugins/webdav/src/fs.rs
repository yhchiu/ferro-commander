use crate::{
    files::Writer,
    session::{Session, kind_of},
    xml::{self, Item},
};
use ferro_net::http::Reader;
use ferro_plugin::vfs::*;
use reqwest::{StatusCode, header::RANGE};
use std::sync::Arc;

/// The files below one folder of a server.
pub struct WebDavFs {
    session: Arc<Session>,
    caps: Caps,
}

impl WebDavFs {
    /// `root` describes the folder that was connected to.
    pub fn new(session: Session, root: &Item) -> Self {
        let mut caps = Caps::WRITE | Caps::RENAME | Caps::WHOLE_FILES;
        if root.quota_available.is_some_and(|bytes| bytes >= 0) {
            caps |= Caps::SPACE;
        }
        // WebDAV itself has no way to set the time.
        if root.is_owncloud {
            caps |= Caps::SET_MODIFIED;
        }
        Self {
            session: Arc::new(session),
            caps,
        }
    }

    /// Asks for an item, or with a depth of 1 also for what is in it.
    fn items(
        &self,
        path: &VPath,
        depth: &'static str,
        question: &'static str,
    ) -> Result<Vec<Item>> {
        let session = &self.session;
        let mut is_folder = depth == "1" || path.is_root();
        session.http.wait(async {
            loop {
                let request = session
                    .request("PROPFIND", session.url(path, is_folder))
                    .header("Depth", depth)
                    .body(question);
                let response = session.send(request).await?;
                match response.status() {
                    StatusCode::MULTI_STATUS => return session.items(response).await,
                    // Some servers insist on the slash after the name of a folder.
                    status if status.is_redirection() && !is_folder => is_folder = true,
                    _ => return Err(session.refusal(response).await),
                }
            }
        })
    }

    /// Sends a request without contents. The answer matters only if it is a refusal.
    fn order(
        &self,
        name: &str,
        path: &VPath,
        is_folder: bool,
        headers: &[(&'static str, &str)],
    ) -> Result<StatusCode> {
        let session = &self.session;
        let mut request = session.request(name, session.url(path, is_folder));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        session.http.wait(async {
            let response = session.send(request).await?;
            let status = response.status();
            if status == StatusCode::MULTI_STATUS {
                // Something below was refused, or everything went well after all.
                let items = session.items(response).await?;
                let refusal = items.iter().find_map(|item| item.refusal);
                return refusal.map_or(Ok(status), |status| Err(kind_of(status).into()));
            }
            if status.is_success() {
                Ok(status)
            } else {
                Err(session.refusal(response).await)
            }
        })
    }
}

impl Vfs for WebDavFs {
    fn label(&self) -> String {
        let mut url = self.session.base.clone();
        let _ = url.set_username(&self.session.user());
        url.as_str().trim_end_matches('/').to_owned()
    }

    fn home(&self) -> VPath {
        VPath::root()
    }

    fn caps(&self) -> Caps {
        self.caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let listed = self.items(dir, "1", xml::LIST).map_err(|refusal| {
            // With a slash after its name, a file does not exist.
            let is_missing = refusal.kind == ErrorKind::NotFound && !dir.is_root();
            if is_missing && self.stat(dir).is_ok_and(|item| item.kind != Kind::Dir) {
                ErrorKind::NotADirectory.into()
            } else {
                refusal
            }
        });
        let (folder, items) = xml::split(listed?);
        if !folder.is_some_and(|folder| folder.is_folder) {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(items.iter().map(|item| item.entry(None)).collect())
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let items = self.items(path, "0", xml::LIST)?;
        let item = items.first().ok_or(ErrorKind::NotFound)?;
        Ok(item.entry(Some(path.name().unwrap_or("/"))))
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let session = &self.session;
        let mut request = session.request("GET", session.url(path, false));
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let response = session.http.wait(async {
            let response = session.send(request).await?;
            match response.status() {
                StatusCode::OK | StatusCode::PARTIAL_CONTENT => Ok(Some(response)),
                // The file ends before, or right there.
                StatusCode::RANGE_NOT_SATISFIABLE => Ok(None),
                _ => Err(session.refusal(response).await),
            }
        })?;
        let Some(response) = response else {
            return Ok(Box::new(std::io::empty()));
        };
        let is_whole = response.status() == StatusCode::OK;
        let skip = if is_whole { offset } else { 0 };
        Ok(Box::new(Reader::new(session.http.clone(), response, skip)))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        if options.mode == WriteMode::Append {
            return Err(ErrorKind::Unsupported.into());
        }
        // Better to know now than after everything was sent. This also makes sure that
        // the login is still valid, since the contents can be sent only once.
        let is_new = match self.stat(path) {
            Ok(old) if old.kind == Kind::Dir => return Err(ErrorKind::IsADirectory.into()),
            Ok(_) if options.mode == WriteMode::CreateNew => {
                return Err(ErrorKind::AlreadyExists.into());
            }
            Ok(_) => false,
            Err(failure) if failure.kind == ErrorKind::NotFound => true,
            Err(failure) => return Err(failure),
        };
        let session = &self.session;
        let mut request = session.request("PUT", session.url(path, false));
        if is_new && options.mode == WriteMode::CreateNew {
            request = request.header("If-None-Match", "*");
        }
        let writer = Writer::new(session.clone(), request, options.size);
        Ok(Box::new(writer))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        let result = self.order("MKCOL", path, true, &[]);
        result.map(drop).map_err(|refusal| {
            // Servers call it "not allowed" or "missing" if there is something.
            if self.stat(path).is_ok() {
                VfsError::new(ErrorKind::AlreadyExists, refusal.message)
            } else {
                refusal
            }
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        if self.stat(path)?.kind == Kind::Dir {
            return Err(ErrorKind::IsADirectory.into());
        }
        self.order("DELETE", path, false, &[]).map(drop)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        // The server would delete everything in it as well.
        if !self.list(path)?.is_empty() {
            return Err(ErrorKind::NotEmpty.into());
        }
        self.order("DELETE", path, true, &[]).map(drop)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let is_folder = self.stat(from)?.kind == Kind::Dir;
        let target = self.session.url(to, is_folder);
        let overwrite = if overwrite { "T" } else { "F" };
        let headers = [("Destination", target.as_str()), ("Overwrite", overwrite)];
        self.order("MOVE", from, is_folder, &headers).map(drop)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let Some(modified) = change
            .modified
            .filter(|_| self.caps.has(Caps::SET_MODIFIED))
        else {
            return Err(ErrorKind::Unsupported.into());
        };
        let session = &self.session;
        let request = session
            .request("PROPPATCH", session.url(path, false))
            .body(xml::set_modified(modified.div_euclid(1000)));
        session.http.wait(async {
            let response = session.send(request).await?;
            if response.status() != StatusCode::MULTI_STATUS {
                return Err(session.refusal(response).await);
            }
            let items = session.items(response).await?;
            match items.iter().find_map(|item| item.refusal) {
                Some(status) => Err(kind_of(status).into()),
                None => Ok(()),
            }
        })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        let items = self.items(path, "0", xml::ABILITIES)?;
        let item = items.first().ok_or(ErrorKind::NotFound)?;
        let free = item
            .quota_available
            .and_then(|bytes| u64::try_from(bytes).ok());
        let free = free.ok_or(ErrorKind::Unsupported)?;
        let used = item.quota_used.and_then(|bytes| u64::try_from(bytes).ok());
        Ok(Space {
            total: free + used.unwrap_or_default(),
            free,
        })
    }
}
