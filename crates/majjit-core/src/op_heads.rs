//! Watches the repository's jj operation heads, so majjit refreshes after jj operations from
//! anywhere, including the working copy snapshots jj takes when its watchman trigger is on.

use anyhow::{Result, anyhow};
use crossbeam_channel::{
    Receiver, RecvTimeoutError, Sender, TryRecvError, TrySendError, bounded, unbounded,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct OperationMonitor {
    changes: Receiver<()>,
    errors: Receiver<anyhow::Error>,
    shutdown: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl OperationMonitor {
    pub fn start(repository: &str) -> Result<Self> {
        Self::start_with_wake(repository, || {})
    }

    pub fn start_with_wake(
        repository: &str,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let operation_heads = operation_heads_dir(Path::new(repository))?;
        let initial = read_heads(&operation_heads)?;
        let wake: Wake = Arc::new(wake);
        let (change_tx, changes) = bounded(1);
        let (error_tx, errors) = unbounded();
        let (shutdown, shutdown_rx) = bounded(0);
        let thread = thread::Builder::new()
            .name("majjit-op-heads".to_string())
            .spawn(move || {
                if let Err(err) = poll(&operation_heads, initial, &change_tx, &shutdown_rx, &wake) {
                    let _ = error_tx.send(err);
                    wake();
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
        // Dropping the sender wakes the polling thread and stops it
        drop(self.shutdown.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn operation_heads_dir(repository: &Path) -> Result<PathBuf> {
    let resolved = repository.canonicalize()?;
    let jj_dir = resolved
        .ancestors()
        .map(|dir| dir.join(".jj"))
        .find(|dir| dir.is_dir())
        .ok_or_else(|| anyhow!("No .jj directory found for {}", repository.display()))?;
    let repo_path = jj_dir.join("repo");
    let repo_path = if repo_path.is_file() {
        // Additional workspaces point at the shared repository rather than
        // keeping their own operation store
        let target = std::fs::read_to_string(repo_path)?;
        jj_dir.join(target.trim_end_matches(['\r', '\n']))
    } else {
        repo_path
    };
    Ok(repo_path.join("op_heads").join("heads"))
}

fn read_heads(operation_heads: &Path) -> Result<Vec<OsString>> {
    let mut heads = Vec::new();
    for entry in std::fs::read_dir(operation_heads)? {
        heads.push(entry?.file_name());
    }
    heads.sort_unstable();
    Ok(heads)
}

fn poll(
    operation_heads: &Path,
    mut previous: Vec<OsString>,
    changes: &Sender<()>,
    shutdown: &Receiver<()>,
    wake: &Wake,
) -> Result<()> {
    // Poll only the small shared head set, without running jj unless that set
    // actually changes
    loop {
        match shutdown.recv_timeout(POLL_INTERVAL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }

        let current = read_heads(operation_heads)?;
        if current != previous {
            if !send_change(changes) {
                return Ok(());
            }
            wake();
            previous = current;
        }
    }
}

fn send_change(changes: &Sender<()>) -> bool {
    match changes.try_send(()) {
        Ok(()) | Err(TrySendError::Full(())) => true,
        Err(TrySendError::Disconnected(())) => false,
    }
}
