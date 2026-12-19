use crate::{
    CommandOutput, CommandResult, FileToOpen, JjEffect, NodeId, Session, SourceLine,
    command::Command, log_tree::DiffLoader, prompt::Answer,
};
use anyhow::{Result, anyhow, bail, ensure};
use crossbeam_channel::{
    Receiver, RecvTimeoutError, Sender, TryRecvError, bounded, select, unbounded,
};
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    thread,
    time::Duration,
};

type Wake = Arc<dyn Fn() + Send + Sync>;

pub enum Request {
    Dispatch(Command),
    SubmitPrompt(Option<Answer>),
}

pub enum WorkerEvent {
    /// Initialization or the entire previous request has finished. The session
    /// is available through [`Worker::session`] until the next submission.
    Ready,
    /// Feedback before each command (including retries) and as its output streams. No response is needed.
    Progress {
        finished: Vec<Arc<CommandOutput>>,
        running: Vec<String>,
        output: String,
    },
    OpenFile(FileToOpen, Reply<()>),
    RunJj(Arc<JjEffect>, Reply<CommandResult>),
    /// Only when started with `frontend_diffs`: reply with the hunks of the file
    /// node, each listing its rows in display order. The frontend keeps the
    /// contents; each hunk's rows follow the line node marked by
    /// [`NodeId::hunk_start`].
    LoadDiff(NodeId, Reply<Vec<Vec<SourceLine>>>),
}

/// Send the outcome once, or drop the reply to cancel the effect
pub struct Reply<T> {
    sender: Sender<Result<T>>,
    frontend: Weak<Sender<Job>>,
}

impl<T> Reply<T> {
    pub fn send(self, result: Result<T>) -> Result<()> {
        ensure!(self.frontend.strong_count() != 0, "Worker stopped");
        self.sender
            .send(result)
            .map_err(|_| anyhow!("Worker stopped"))
    }
}

type Job = (Box<Session>, Request);

enum Message {
    Session(Result<Box<Session>>),
    Event(WorkerEvent),
}

/// Runs one request at a time on a background thread. Dropping the handle
/// disconnects without blocking on the thread.
pub struct Worker {
    requests: Arc<Sender<Job>>,
    events: Receiver<Message>,
    session: Option<Box<Session>>,
}

impl Worker {
    pub fn start(repository: String, caller_cwd: PathBuf, revset: String) -> Result<Self> {
        Self::start_with_wake(repository, caller_cwd, revset, false, false, || {})
    }

    /// With `frontend_diffs`, file diffs come from [`WorkerEvent::LoadDiff`] instead of `jj diff`.
    /// With `capture_views`, view commands stream output directly instead of emitting [`WorkerEvent::RunJj`].
    pub fn start_with_wake(
        repository: String,
        caller_cwd: PathBuf,
        revset: String,
        frontend_diffs: bool,
        capture_views: bool,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::spawn(wake, frontend_diffs, capture_views, move |diff_loader| {
            Session::new(&repository, caller_cwd, revset, diff_loader)
        })
    }

    fn spawn(
        wake: impl Fn() + Send + Sync + 'static,
        frontend_diffs: bool,
        capture_views: bool,
        init: impl FnOnce(DiffLoader) -> Result<Session> + Send + 'static,
    ) -> Result<Self> {
        let (requests, jobs) = unbounded();
        let requests = Arc::new(requests);
        let (events_tx, events) = unbounded();
        let worker_thread = Arc::new(WorkerThread {
            jobs,
            events: events_tx,
            frontend: Arc::downgrade(&requests),
            wake: Arc::new(wake),
            capture_views,
        });
        let diff_loader: DiffLoader = if frontend_diffs {
            // Sessions hold only a weak reference since queued jobs own sessions
            let worker_thread = Arc::downgrade(&worker_thread);
            Some(Arc::new(move |file: NodeId| {
                let path = file.file_path().unwrap_or_default().to_owned();
                worker_thread
                    .upgrade()
                    .ok_or_else(|| anyhow!("Worker stopped"))?
                    .ask(|reply| WorkerEvent::LoadDiff(file, reply))?
                    .ok_or_else(|| anyhow!("Cancelled loading the diff of {path}"))
            }))
        } else {
            None
        };
        thread::Builder::new()
            .name("majjit-worker".into())
            .spawn(move || worker_thread.run(init(diff_loader)))?;
        Ok(Self {
            requests,
            events,
            session: None,
        })
    }

    /// The session is unavailable during startup and while processing a request
    pub fn session(&self) -> Option<&Session> {
        self.session.as_deref()
    }

    pub fn session_mut(&mut self) -> Option<&mut Session> {
        self.session.as_deref_mut()
    }

    pub fn submit(&mut self, request: Request) -> Result<()> {
        let session = self
            .session
            .take()
            .ok_or_else(|| anyhow!("Worker is busy"))?;
        self.requests
            .send((session, request))
            .map_err(|_| anyhow!("Worker stopped"))
    }

    /// Non-blocking check for the next worker event
    pub fn try_recv(&mut self) -> Result<Option<WorkerEvent>> {
        match self.events.try_recv() {
            Ok(message) => self.handle_message(message),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!("Worker stopped"),
        }
    }

    /// Returns `None` if no event is available; `Duration::ZERO` never blocks
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<WorkerEvent>> {
        match self.events.recv_timeout(timeout) {
            Ok(message) => self.handle_message(message),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Worker stopped"),
        }
    }

    fn handle_message(&mut self, message: Message) -> Result<Option<WorkerEvent>> {
        match message {
            Message::Session(session) => {
                self.session = Some(session?);
                Ok(Some(WorkerEvent::Ready))
            }
            Message::Event(event) => Ok(Some(event)),
        }
    }
}

#[cfg(feature = "test-fixtures")]
pub fn fixture() -> Result<Worker> {
    Worker::spawn(|| {}, false, false, |_| crate::model::fixture())
}

struct WorkerThread {
    jobs: Receiver<Job>,
    events: Sender<Message>,
    frontend: Weak<Sender<Job>>,
    wake: Wake,
    capture_views: bool,
}

impl WorkerThread {
    fn run(&self, initial: Result<Session>) {
        let mut session = match initial {
            Ok(session) => Box::new(session),
            Err(err) => {
                let _ = self.send_message(Message::Session(Err(err)));
                return;
            }
        };
        if let Err(err) = self.drain_queue(&mut session) {
            Self::report_error(&mut session, err);
        }

        while self.send_message(Message::Session(Ok(session))).is_ok() {
            let Ok((next, request)) = self.jobs.recv() else {
                break;
            };
            session = next;
            if let Err(err) = self.execute_request(&mut session, request) {
                Self::report_error(&mut session, err);
            }
        }
    }

    fn execute_request(&self, session: &mut Session, request: Request) -> Result<()> {
        match request {
            Request::Dispatch(command) => session.dispatch(command, |file| {
                self.ask(|reply| WorkerEvent::OpenFile(file, reply))
            }),
            Request::SubmitPrompt(answer) => session.submit_prompt(answer),
        }?;
        self.drain_queue(session)
    }

    fn drain_queue(&self, session: &mut Session) -> Result<()> {
        session.process_jj_command_queue(
            self.capture_views,
            |finished, running, output| {
                self.send(WorkerEvent::Progress {
                    finished: finished.to_vec(),
                    running: running.to_vec(),
                    output: output.to_owned(),
                })
            },
            |effect| self.ask(|reply| WorkerEvent::RunJj(effect, reply)),
        )
    }

    fn report_error(session: &mut Session, err: anyhow::Error) {
        session.clear();
        session.display_error_lines(&err);
    }

    fn send_message(&self, message: Message) -> Result<()> {
        self.events
            .send(message)
            .map_err(|_| anyhow!("Frontend stopped"))?;
        (self.wake)();
        Ok(())
    }

    fn send(&self, event: WorkerEvent) -> Result<()> {
        self.send_message(Message::Event(event))
    }

    fn ask<T>(&self, event: impl FnOnce(Reply<T>) -> WorkerEvent) -> Result<Option<T>> {
        let (sender, response) = bounded(1);
        self.send(event(Reply {
            sender,
            frontend: self.frontend.clone(),
        }))?;
        // No new job can be submitted until Ready, so only shutdown can wake jobs here
        select! {
            recv(response) -> result => result.ok().transpose(),
            recv(self.jobs) -> _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn closing_a_busy_worker_does_not_wait_for_the_operation() -> Result<()> {
        let (started, running) = bounded(0);
        let (release, blocked) = bounded(0);
        let worker = Worker::spawn(
            || {},
            false,
            false,
            move |_| {
                started.send(())?;
                blocked.recv()?;
                crate::model::fixture()
            },
        )?;
        running.recv_timeout(Duration::from_secs(5))?;

        let (closed, done) = bounded(0);
        thread::spawn(move || {
            drop(worker);
            closed.send(())
        });
        done.recv_timeout(Duration::from_secs(5))?;
        release.send(())?;
        Ok(())
    }

    #[test]
    fn wake_callback_fires_and_try_recv_drains_ready() -> Result<()> {
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = wakes.clone();
        let (tx, rx) = bounded(1);
        let mut worker = Worker::spawn(
            move || {
                wakes_clone.fetch_add(1, Ordering::SeqCst);
                let _ = tx.try_send(());
            },
            false,
            false,
            |_| crate::model::fixture(),
        )?;
        rx.recv_timeout(Duration::from_secs(5))?;
        assert!(matches!(worker.try_recv()?, Some(WorkerEvent::Ready)));
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        assert!(worker.try_recv()?.is_none());
        Ok(())
    }
}
