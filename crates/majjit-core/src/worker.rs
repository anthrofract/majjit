use crate::{CommandOutput, FileToOpen, JjEffect, Session, command::Command, prompt::Answer};
use anyhow::{Result, anyhow, bail, ensure};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, select, unbounded};
use std::{
    process::Output,
    sync::{Arc, Weak},
    thread,
    time::Duration,
};

pub enum Request {
    Dispatch(Command),
    SubmitPrompt(Option<Answer>),
}

pub enum WorkerEvent {
    /// Initialization or the entire previous request has finished. The session
    /// is available through [`Worker::session`] until the next submission.
    Ready,
    /// Feedback before each command, including retries. No response is needed.
    Progress {
        finished: Vec<Arc<CommandOutput>>,
        running: Vec<String>,
    },
    OpenFile(FileToOpen, Reply<()>),
    RunJj(Arc<JjEffect>, Reply<Output>),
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

/// Runs one request at a time. Dropping the handle disconnects the worker
/// without waiting for an active subprocess or cancelling it.
pub struct Worker {
    requests: Arc<Sender<Job>>,
    events: Receiver<Message>,
    session: Option<Box<Session>>,
}

impl Worker {
    pub fn start(repository: String, revset: String) -> Result<Self> {
        Self::spawn(move || Session::new(&repository, revset))
    }

    fn spawn(init: impl FnOnce() -> Result<Session> + Send + 'static) -> Result<Self> {
        let (requests, jobs) = unbounded();
        let requests = Arc::new(requests);
        let (events_tx, events) = unbounded();
        let worker_thread = WorkerThread {
            jobs,
            events: events_tx,
            frontend: Arc::downgrade(&requests),
        };
        thread::Builder::new()
            .name("majjit-worker".into())
            .spawn(move || worker_thread.run(init()))?;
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

    /// Returns `None` if no event is available; `Duration::ZERO` never blocks
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<WorkerEvent>> {
        match self.events.recv_timeout(timeout) {
            Ok(Message::Session(session)) => {
                self.session = Some(session?);
                Ok(Some(WorkerEvent::Ready))
            }
            Ok(Message::Event(event)) => Ok(Some(event)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Worker stopped"),
        }
    }
}

#[cfg(feature = "test-fixtures")]
pub fn fixture() -> Result<Worker> {
    Worker::spawn(crate::model::fixture)
}

struct WorkerThread {
    jobs: Receiver<Job>,
    events: Sender<Message>,
    frontend: Weak<Sender<Job>>,
}

impl WorkerThread {
    fn run(self, initial: Result<Session>) {
        let mut session = match initial {
            Ok(session) => Box::new(session),
            Err(err) => {
                let _ = self.events.send(Message::Session(Err(err)));
                return;
            }
        };
        if let Err(err) = self.drain_queue(&mut session) {
            Self::report_error(&mut session, err);
        }

        while self.events.send(Message::Session(Ok(session))).is_ok() {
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
            |finished, running| {
                self.send(WorkerEvent::Progress {
                    finished: finished.to_vec(),
                    running: running.to_vec(),
                })
            },
            |effect| self.ask(|reply| WorkerEvent::RunJj(effect, reply)),
        )
    }

    fn report_error(session: &mut Session, err: anyhow::Error) {
        session.clear();
        session.display_error_lines(&err);
    }

    fn send(&self, event: WorkerEvent) -> Result<()> {
        self.events
            .send(Message::Event(event))
            .map_err(|_| anyhow!("Frontend stopped"))
    }

    fn ask<T>(&self, event: impl FnOnce(Reply<T>) -> WorkerEvent) -> Result<Option<T>> {
        let (sender, response) = bounded(1);
        self.send(event(Reply {
            sender,
            frontend: self.frontend.clone(),
        }))?;
        // No new job can be submitted until Ready, but shutdown must interrupt a pending reply
        select! {
            recv(response) -> result => result.ok().transpose(),
            recv(self.jobs) -> _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_busy_worker_does_not_wait_for_the_operation() -> Result<()> {
        let (started, running) = bounded(0);
        let (release, blocked) = bounded(0);
        let worker = Worker::spawn(move || {
            started.send(())?;
            blocked.recv()?;
            crate::model::fixture()
        })?;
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
}
