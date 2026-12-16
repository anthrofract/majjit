use crate::{FileToOpen, JjEffect, Session, command::Command, prompt::Answer};
use anyhow::{Result, anyhow, bail};
use std::{
    process::Output,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum Request {
    Dispatch(Command),
    SubmitPrompt(Option<Answer>),
    /// Runs one step of the jj command queue
    ProcessQueue,
}

/// Initializes the session on a dedicated thread and returns it to the frontend
/// between requests. Request failures appear in `Session::info`.
pub struct Worker {
    requests: Option<Sender<(Box<Session>, Request)>>,
    results: Receiver<Result<Box<Session>>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(
        repository: String,
        revset: String,
        mut open: impl FnMut(FileToOpen<'_>) -> Result<()> + Send + 'static,
        mut run_jj: impl FnMut(&JjEffect) -> Result<Output> + Send + 'static,
    ) -> Result<Self> {
        let (requests, requests_rx) = channel::<(Box<Session>, Request)>();
        let (results_tx, results) = channel();
        let thread = thread::Builder::new()
            .name("majjit-worker".into())
            .spawn(move || {
                let started = Session::new(&repository, revset).map(Box::new);
                let failed = started.is_err();
                if results_tx.send(started).is_err() || failed {
                    return;
                }
                for (mut session, request) in requests_rx {
                    let result = match request {
                        Request::Dispatch(command) => session.dispatch(command, &mut open),
                        Request::SubmitPrompt(answer) => session.submit_prompt(answer),
                        Request::ProcessQueue => session.process_jj_command_queue(&mut run_jj),
                    };
                    if let Err(err) = result {
                        session.clear();
                        session.display_error_lines(&err);
                    }
                    if results_tx.send(Ok(session)).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            thread: Some(thread),
        })
    }

    pub fn submit(&self, session: Box<Session>, request: Request) -> Result<()> {
        let requests = self.requests.as_ref().expect("requests close only on drop");
        requests
            .send((session, request))
            .map_err(|_| anyhow!("Worker stopped"))
    }

    /// Returns `None` while the worker is busy; `Duration::ZERO` never blocks
    pub fn wait_timeout(&self, timeout: Duration) -> Result<Option<Box<Session>>> {
        match self.results.recv_timeout(timeout) {
            Ok(result) => result.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Worker stopped"),
        }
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
