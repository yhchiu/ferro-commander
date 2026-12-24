//! What plugins want from the user. They wait for it on their own thread.

use egui::Context;
use ferro_plugin::{Answer, Keeper, Page, Question, User};
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::Duration,
};

/// A question that somebody waits for. Dropping it leaves it unanswered, which ends what
/// it was about.
pub struct Asked {
    pub question: Question,
    reply: Sender<Answer>,
}

impl Asked {
    pub fn answer(&self, values: BTreeMap<String, String>) {
        // Fails if the plugin has given up.
        let _ = self.reply.send(Answer { values });
    }
}

/// A page in the browser that a plugin waits for. Dropping it ends the waiting.
pub struct Waiting {
    pub page: Page,
    /// Gone as soon as the plugin has what it needs.
    plugin: Weak<()>,
    _user: Sender<()>,
}

impl Waiting {
    pub fn is_over(&self) -> bool {
        self.plugin.strong_count() == 0
    }
}

/// Passes questions on to the window.
pub struct Asker {
    questions: Mutex<Sender<Asked>>,
    context: Context,
    site: Option<ForSite>,
}

/// What is possible only for connections.
struct ForSite {
    pages: Mutex<Sender<Waiting>>,
    keeper: Arc<dyn Keeper>,
}

impl Asker {
    pub fn new(questions: Sender<Asked>, context: &Context) -> Self {
        Self {
            questions: Mutex::new(questions),
            context: context.clone(),
            site: None,
        }
    }

    /// Lets the plugin open pages in the browser and keep secrets. Returns what arrives
    /// when it does the first.
    pub fn with_browser(&mut self, keeper: Arc<dyn Keeper>) -> Receiver<Waiting> {
        let (pages, arriving) = channel();
        let pages = Mutex::new(pages);
        self.site = Some(ForSite { pages, keeper });
        arriving
    }
}

/// Whether an address is a page and nothing else that the system could open.
fn is_page(address: &str) -> bool {
    let is_web = ["https://", "http://"].iter().any(|scheme| {
        let start = address.get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    is_web && address.bytes().all(|byte| byte.is_ascii_graphic())
}

impl User for Asker {
    fn ask(&self, question: &Question) -> Result<Answer> {
        let (reply, answer) = channel();
        let question = question.clone();
        let questions = self
            .questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Neither works anymore once the window is closed.
        let sent = questions.send(Asked { question, reply });
        drop(questions);
        self.context.request_repaint();
        let answer = sent.ok().and_then(|()| answer.recv().ok());
        answer.ok_or_else(|| ErrorKind::Cancelled.into())
    }

    fn browse(&self, page: &Page, is_done: &mut dyn FnMut() -> bool) -> Result<()> {
        let site = self.site.as_ref().ok_or(ErrorKind::Unsupported)?;
        if !is_page(&page.address) {
            return Err(VfsError::other(format!("no page: {}", page.address)));
        }
        let (user, answer) = channel();
        let plugin = Arc::new(());
        let waiting = Waiting {
            page: page.clone(),
            plugin: Arc::downgrade(&plugin),
            _user: user,
        };
        let pages = site.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let sent = pages.send(waiting);
        drop(pages);
        sent.map_err(|_| ErrorKind::Cancelled)?;
        self.context.request_repaint();
        while !is_done() {
            let gone = answer.recv_timeout(Duration::from_millis(100));
            if gone != Err(RecvTimeoutError::Timeout) {
                return Err(ErrorKind::Cancelled.into());
            }
        }
        drop(plugin);
        self.context.request_repaint();
        Ok(())
    }

    fn keeper(&self) -> Option<Arc<dyn Keeper>> {
        Some(self.site.as_ref()?.keeper.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_are_opened() {
        for address in ["https://login.example/?a=b%20c", "HTTP://127.0.0.1:8080/"] {
            assert!(is_page(address), "{address}");
        }
        for address in [
            "",
            "file:///etc",
            "calc.exe",
            "https:",
            "https://a b",
            "http://ä.example",
        ] {
            assert!(!is_page(address), "{address}");
        }
    }
}
