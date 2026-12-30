//! The thread that renames many files (task #369), seen from the app: how far it is, what it asks, and what came of it. Quitting waits for it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::file_stamp::Asked;
use crate::rename_batch::{remove_empty, run, Answer, Outcome, Question, Talk, Unit};
use crate::rename_list::{Left, List};

/// What's to be done.
pub struct Job {
    pub units: Vec<Unit>,
    /// What their files were when somebody saw the new names, or for an Undo when they got them.
    pub(crate) asked: Option<Asked>,
    /// It's an Undo. These folders were made for what is undone, and go afterwards if they're empty.
    pub undoes: Option<Vec<PathBuf>>,
    /// Where the list is kept while it's at work. `None` in tests, which leave no files with whoever runs them.
    pub lists: Option<PathBuf>,
    /// It goes on from an earlier Blaze, whose list ends with it.
    pub left: Option<Left>,
}

enum Say {
    Done(usize),
    Ask(Question),
    /// `Err`: nobody has touched anything, and why.
    End(Result<Outcome, String>),
}

pub struct Renaming {
    stop: Arc<AtomicBool>,
    /// Blaze is going, and with it the Undo. So what's half done then is asked about at the next start, as after a crash.
    quits: Arc<AtomicBool>,
    hear: Receiver<Say>,
    /// Dropped to say Stop.
    answers: Option<Sender<Answer>>,
    pub done: usize,
}

/// Something new from the thread.
pub enum News {
    Question(Question),
    End(Result<Outcome, String>),
}

impl Renaming {
    pub fn start(job: Job) -> std::io::Result<Renaming> {
        let (tell, hear) = channel();
        let (answers, answer) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let quits = Arc::new(AtomicBool::new(false));
        let (stopped, gone) = (stop.clone(), quits.clone());
        let work = move || {
            let end = begin(job, &stopped, &gone, &tell, &answer);
            let _ = tell.send(Say::End(end));
        };
        std::thread::Builder::new()
            .name("rename".into())
            .spawn(work)?;
        Ok(Renaming {
            stop,
            quits,
            hear,
            answers: Some(answers),
            done: 0,
        })
    }

    pub fn poll(&mut self) -> Option<News> {
        loop {
            match self.hear.try_recv().ok()? {
                Say::Done(n) => self.done = n,
                Say::Ask(question) => return Some(News::Question(question)),
                Say::End(end) => return Some(News::End(end)),
            }
        }
    }

    pub fn answer(&self, answer: Answer) {
        if let Some(answers) = &self.answers {
            let _ = answers.send(answer);
        }
    }

    /// Finish the one it's at, and then no more. What's done has an Undo.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// The same because Blaze is going.
    pub fn stop_and_quit(&self) {
        self.quits.store(true, Ordering::Relaxed);
        self.stop();
        self.answer(Answer::Stop);
    }

    /// Finish the one it's at, and wait for that. `None`: it takes longer than somebody wants to wait. Then the list stays for the next start.
    pub fn end_now(&mut self, timeout: Duration) -> Option<Result<Outcome, String>> {
        self.stop_and_quit();
        self.answers = None;
        let until = Instant::now() + timeout;
        loop {
            match self
                .hear
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .ok()?
            {
                Say::End(end) => return Some(end),
                Say::Done(n) => self.done = n,
                Say::Ask(_) => {}
            }
        }
    }
}

fn begin(
    job: Job,
    stop: &AtomicBool,
    quits: &AtomicBool,
    tell: &Sender<Say>,
    answer: &Receiver<Answer>,
) -> Result<Outcome, String> {
    let mut list = match &job.lists {
        None => None,
        Some(folder) => Some(
            List::begin(folder, &job.units, job.undoes.as_deref()).map_err(|e| {
                format!(
                    "Nothing was renamed, because Blaze can't write down the old names first: {e}"
                )
            })?,
        ),
    };
    let mut talk = Talk {
        asked: job.asked.as_ref(),
        stop,
        progress: &mut |n| _ = tell.send(Say::Done(n)),
        ask: &mut |question| {
            let _ = tell.send(Say::Ask(question));
            answer.recv().unwrap_or(Answer::Stop)
        },
    };
    let mut out = run(&job.units, &mut talk, list.as_mut());
    let files = out.renamed.iter().flat_map(|u| &u.files);
    out.are = Asked::now(files.map(|m| m.to.clone()).collect::<Vec<_>>());
    remove_empty(job.undoes.as_deref().unwrap_or_default());
    // It stays when one is neither here nor there, as a drive that was pulled out comes back, and when Blaze goes before it's done.
    let odd = out.renamed.iter().any(|u| u.counts == 0);
    let gone = out.stopped && quits.load(Ordering::Relaxed);
    if !odd && !gone {
        list.into_iter().for_each(List::end);
        job.left.into_iter().for_each(Left::end);
    }
    Ok(out)
}
