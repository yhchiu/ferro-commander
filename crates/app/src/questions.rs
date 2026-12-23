//! Questions of plugins, which wait for the answer on their own thread.

use egui::Context;
use ferro_plugin::{Answer, Question, User};
use ferro_vfs::{ErrorKind, Result};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, PoisonError,
        mpsc::{Sender, channel},
    },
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

/// Passes questions on to the window.
pub struct Asker {
    questions: Mutex<Sender<Asked>>,
    context: Context,
}

impl Asker {
    pub fn new(questions: Sender<Asked>, context: &Context) -> Self {
        Self {
            questions: Mutex::new(questions),
            context: context.clone(),
        }
    }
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
}
