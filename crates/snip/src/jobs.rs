//! Background work: a job runs on a thread, reports progress through a channel and wakes the UI.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Instant;

pub use snip_media::Cancel;

/// Wakes the UI thread (cpui's `Waker`).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub enum JobMsg<T> {
    Progress(f64),
    /// A line for the "last ffmpeg commands" log.
    Command(String),
    Done(T),
}

pub struct JobSender<T>(Sender<JobMsg<T>>, Waker);

impl<T> Clone for JobSender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl<T> JobSender<T> {
    pub fn progress(&self, progress: f64) {
        let _ = self.0.send(JobMsg::Progress(progress));
        (self.1)();
    }

    pub fn command(&self, command: String) {
        let _ = self.0.send(JobMsg::Command(command));
        (self.1)();
    }

    pub fn finish(&self, result: T) {
        let _ = self.0.send(JobMsg::Done(result));
        (self.1)();
    }
}

/// A running job. Poll it with [`Job::poll`] every frame; the result arrives as `Done`.
pub struct Job<T> {
    pub cancel: Cancel,
    rx: Receiver<JobMsg<T>>,
}

impl<T: Send + 'static> Job<T> {
    /// Starts `run` on a thread. The job must check `cancel` and pass it to every ffmpeg process.
    /// The closure's return value is delivered as the result. A closure may instead call
    /// `sender.finish(..)` itself and return `()` — the generic `T` is then `()`.
    pub fn spawn(waker: Waker, run: impl FnOnce(Cancel, JobSender<T>) -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let cancel = Cancel::new();
        let job_cancel = cancel.clone();
        std::thread::Builder::new()
            .name("snip-job".into())
            .spawn(move || {
                let sender = JobSender(tx, waker);
                let result = run(job_cancel, sender.clone());
                sender.finish(result);
            })
            .expect("spawn job");
        Self { cancel, rx }
    }

    /// Drains the channel: progress and commands are reported, the result returned once.
    pub fn poll(&mut self, on_progress: &mut dyn FnMut(f64), on_command: &mut dyn FnMut(String)) -> Option<T> {
        let mut result = None;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                JobMsg::Progress(p) => on_progress(p),
                JobMsg::Command(c) => on_command(c),
                JobMsg::Done(r) => result = Some(r),
            }
        }
        result
    }
}

/// The "working" overlay: what is running, since when, and how to stop it.
#[derive(Debug, Clone)]
pub struct Working {
    pub text: String,
    pub started: Instant,
    pub progress: Option<f64>,
    pub cancel: Cancel,
}

impl Working {
    pub fn new(text: &str, cancel: Cancel) -> Self {
        Self { text: text.to_owned(), started: Instant::now(), progress: None, cancel }
    }

    pub fn elapsed_seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}
