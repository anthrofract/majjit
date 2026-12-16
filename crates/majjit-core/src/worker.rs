use crate::{FileToOpen, JjEffect, Session, command::Command, prompt::Answer};
use anyhow::{Result, anyhow, bail, ensure};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, select, unbounded};
use std::{
    process::Output,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum Request {
    Dispatch(Command),
    SubmitPrompt(Option<Answer>),
    /// Runs one step of the jj command queue
    ProcessQueue,
}

pub enum WorkerEvent {
    Ready(Box<Session>),
    OpenFile(FileToOpen, Reply<()>),
    RunJj(Arc<JjEffect>, Reply<Output>),
}

/// Send the outcome once, or drop the reply to cancel the effect
pub struct Reply<T>(Sender<Result<T>>);

impl<T> Reply<T> {
    pub fn send(self, result: Result<T>) -> Result<()> {
        self.0.send(result).map_err(|_| anyhow!("Worker stopped"))
    }
}

type Job = (Box<Session>, Request);

/// Initializes the session on a dedicated thread and returns it between requests
pub struct Worker {
    requests: Option<Sender<Job>>,
    events: Receiver<Result<WorkerEvent>>,
    ready: bool,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(repository: String, revset: String) -> Result<Self> {
        let (requests, jobs) = unbounded::<Job>();
        let (events_tx, events) = unbounded();
        let thread = thread::Builder::new()
            .name("majjit-worker".into())
            .spawn(move || {
                let mut session = match Session::new(&repository, revset) {
                    Ok(session) => Box::new(session),
                    Err(err) => {
                        let _ = events_tx.send(Err(err));
                        return;
                    }
                };
                while events_tx.send(Ok(WorkerEvent::Ready(session))).is_ok() {
                    let Ok((mut next, request)) = jobs.recv() else {
                        break;
                    };
                    let result = match request {
                        Request::Dispatch(command) => next.dispatch(command, |file| {
                            ask(&jobs, &events_tx, |reply| {
                                WorkerEvent::OpenFile(file, reply)
                            })
                        }),
                        Request::SubmitPrompt(answer) => next.submit_prompt(answer),
                        Request::ProcessQueue => next.process_jj_command_queue(|effect| {
                            ask(&jobs, &events_tx, |reply| WorkerEvent::RunJj(effect, reply))
                        }),
                    };
                    if let Err(err) = result {
                        next.clear();
                        next.display_error_lines(&err);
                    }
                    session = next;
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            events,
            ready: false,
            thread: Some(thread),
        })
    }

    pub fn submit(&mut self, session: Box<Session>, request: Request) -> Result<()> {
        ensure!(self.ready, "Worker is busy");
        self.requests
            .as_ref()
            .unwrap()
            .send((session, request))
            .map_err(|_| anyhow!("Worker stopped"))?;
        self.ready = false;
        Ok(())
    }

    /// Returns `None` if no event is available; `Duration::ZERO` never blocks
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<WorkerEvent>> {
        match self.events.recv_timeout(timeout) {
            Ok(event) => {
                let event = event?;
                self.ready = matches!(event, WorkerEvent::Ready(_));
                Ok(Some(event))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Worker stopped"),
        }
    }
}

fn ask<T>(
    jobs: &Receiver<Job>,
    events: &Sender<Result<WorkerEvent>>,
    event: impl FnOnce(Reply<T>) -> WorkerEvent,
) -> Result<Option<T>> {
    let (reply, response) = bounded(1);
    events
        .send(Ok(event(Reply(reply))))
        .map_err(|_| anyhow!("Frontend stopped"))?;
    // No new job can be submitted until Ready, but shutdown must interrupt a pending reply
    select! {
        recv(response) -> result => result.ok().transpose(),
        recv(jobs) -> _ => Ok(None),
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.requests.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
