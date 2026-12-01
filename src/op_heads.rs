//! Watches the repository's jj operation heads, so majjit refreshes after jj operations from
//! anywhere, including the working copy snapshots jj takes when its watchman trigger is on.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{
        Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError, channel,
        sync_channel,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Result, anyhow};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

pub struct OperationMonitor {
    changes: Receiver<()>,
    errors: Receiver<anyhow::Error>,
    shutdown: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl OperationMonitor {
    pub fn start(repository: &str) -> Result<Self> {
        let operation_heads = operation_heads_dir(Path::new(repository))?;
        let (change_tx, changes) = sync_channel(1);
        let (error_tx, errors) = channel();
        let (shutdown, shutdown_rx) = channel();
        let thread = thread::Builder::new()
            .name("majjit-op-heads".to_string())
            .spawn(move || {
                if let Err(err) = poll(&operation_heads, &change_tx, &shutdown_rx) {
                    let _ = error_tx.send(err);
                }
            })?;

        Ok(Self {
            changes,
            errors,
            shutdown: Some(shutdown),
            thread: Some(thread),
        })
    }

    pub fn take_change(&self) -> Result<bool> {
        match self.errors.try_recv() {
            Ok(err) => return Err(err),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                return Err(anyhow!("Operation monitor stopped unexpectedly"));
            }
        }

        match self.changes.try_recv() {
            Ok(()) => Ok(true),
            Err(TryRecvError::Empty) => Ok(false),
            Err(TryRecvError::Disconnected) => {
                Err(anyhow!("Operation monitor stopped unexpectedly"))
            }
        }
    }
}

impl Drop for OperationMonitor {
    fn drop(&mut self) {
        // Dropping the sender wakes the polling thread and stops it.
        drop(self.shutdown.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn operation_heads_dir(repository: &Path) -> Result<PathBuf> {
    let jj_dir = repository.join(".jj");
    let repo_path = jj_dir.join("repo");
    let repo_path = if repo_path.is_file() {
        // Additional workspaces point at the shared repository rather than
        // keeping their own operation store.
        jj_dir.join(std::fs::read_to_string(repo_path)?)
    } else {
        repo_path
    };
    Ok(repo_path.join("op_heads").join("heads"))
}

fn poll(operation_heads: &Path, changes: &SyncSender<()>, shutdown: &Receiver<()>) -> Result<()> {
    // Poll only the small shared head set, without running jj unless that set
    // actually changes.
    let mut previous = Vec::new();
    let mut current = Vec::new();
    loop {
        current.clear();
        for entry in std::fs::read_dir(operation_heads)? {
            current.push(entry?.file_name());
        }
        current.sort_unstable();
        if current != previous && !send_change(changes) {
            return Ok(());
        }
        std::mem::swap(&mut previous, &mut current);

        match shutdown.recv_timeout(POLL_INTERVAL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn send_change(changes: &SyncSender<()>) -> bool {
    match changes.try_send(()) {
        Ok(()) | Err(TrySendError::Full(())) => true,
        Err(TrySendError::Disconnected(())) => false,
    }
}
