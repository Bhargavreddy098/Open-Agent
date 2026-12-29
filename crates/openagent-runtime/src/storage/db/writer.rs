//! Shared bounded `SQLite` writer actor and injectable [`ArtifactExists`] seam (`G3`, `G4`).

use super::{LeaseOwner, SqliteError, SqliteStore};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

/// Maximum number of queued durable operations accepted by [`SqliteWriter`] before applying
/// backpressure to synchronous callers.
pub const MAX_SQLITE_WRITER_QUEUE: usize = 128;

const MAX_PENDING_LEASE_RELEASES: usize = MAX_SQLITE_WRITER_QUEUE * 4;

/// Injectable read-only seam checking whether a content-addressed artifact exists on disk.
///
/// Bound to the content-addressed artifact store in Task `4.6.4` so Task `4.3.5` startup
/// reconciliation can detect `ArtifactMissing` without a forward module dependency.
pub trait ArtifactExists: Send + Sync {
    /// Returns `true` if `artifact_id` is durably present and readable.
    fn exists(&self, artifact_id: &str) -> bool;
}

type WriteJob = Box<dyn FnOnce(&mut SqliteStore) + Send + 'static>;

struct PendingLeaseRelease {
    lease_id: String,
    owner: LeaseOwner,
}

struct QueueState {
    jobs: VecDeque<WriteJob>,
    pending_releases: VecDeque<PendingLeaseRelease>,
    shutting_down: bool,
    stopped: bool,
}

impl QueueState {
    fn new() -> Self {
        Self {
            jobs: VecDeque::new(),
            pending_releases: VecDeque::new(),
            shutting_down: false,
            stopped: false,
        }
    }

    fn enqueue_pending_release(&mut self, lease_id: String, owner: LeaseOwner) -> bool {
        if self.stopped {
            return false;
        }
        if self
            .pending_releases
            .iter()
            .any(|item| item.lease_id == lease_id && item.owner == owner)
        {
            return true;
        }
        if self.pending_releases.len() >= MAX_PENDING_LEASE_RELEASES {
            tracing::warn!(
                lease_id = %lease_id,
                "pending lease release slot full; falling back to startup stale-lease reclaim"
            );
            return false;
        }
        self.pending_releases
            .push_back(PendingLeaseRelease { lease_id, owner });
        true
    }
}

struct WriterShared {
    state: Mutex<QueueState>,
    notify_worker: Condvar,
    notify_space: Condvar,
}

impl WriterShared {
    fn new() -> Self {
        Self {
            state: Mutex::new(QueueState::new()),
            notify_worker: Condvar::new(),
            notify_space: Condvar::new(),
        }
    }

    fn mark_stopped_and_wake_all(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.stopped = true;
            state.shutting_down = true;
            // Dropping jobs drops their reply channels, immediately unblocking all waiters.
            state.jobs.clear();
        }
        self.notify_worker.notify_all();
        self.notify_space.notify_all();
    }
}

enum NextWork {
    Job(WriteJob),
    Release(PendingLeaseRelease),
    Exit,
}

fn next_work_item(shared: &WriterShared) -> NextWork {
    let Ok(mut state) = shared.state.lock() else {
        return NextWork::Exit;
    };
    loop {
        if let Some(release) = state.pending_releases.pop_front() {
            return NextWork::Release(release);
        }
        if let Some(job) = state.jobs.pop_front() {
            shared.notify_space.notify_one();
            return NextWork::Job(job);
        }
        if state.shutting_down || state.stopped {
            state.stopped = true;
            return NextWork::Exit;
        }
        match shared.notify_worker.wait(state) {
            Ok(guard) => state = guard,
            Err(_) => return NextWork::Exit,
        }
    }
}

fn run_writer_loop(mut store: SqliteStore, shared: &WriterShared) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        loop {
            match next_work_item(shared) {
                NextWork::Release(release) => {
                    if let Err(err) = store.release_lease(&release.lease_id, &release.owner) {
                        tracing::warn!(
                            error = %err,
                            lease_id = %release.lease_id,
                            "deferred lease release failed on sqlite writer actor"
                        );
                    }
                }
                NextWork::Job(job) => job(&mut store),
                NextWork::Exit => break,
            }
        }
    }));
    shared.mark_stopped_and_wake_all();
    if outcome.is_err() {
        tracing::error!("sqlite writer actor panicked; marking writer stopped and failing waiters");
    }
}

fn spawn_writer(store: SqliteStore) -> Result<(SqliteWriterHandle, JoinHandle<()>), SqliteError> {
    let shared = Arc::new(WriterShared::new());
    let thread_shared = Arc::clone(&shared);
    let join = thread::Builder::new()
        .name("openagent-sqlite-writer".to_owned())
        .spawn(move || {
            run_writer_loop(store, &thread_shared);
        })?;
    let handle = SqliteWriterHandle { shared };
    Ok((handle, join))
}

/// Cloneable handle to the single shared [`SqliteWriter`] actor.
///
/// Uses a single mutex-and-condvar queue so non-blocking lease releases and shutdown drains
/// share one linearization point with zero lost-wakeup window.
#[derive(Clone)]
pub struct SqliteWriterHandle {
    shared: Arc<WriterShared>,
}

impl std::fmt::Debug for SqliteWriterHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqliteWriterHandle")
            .field("stopped", &self.is_stopped())
            .finish()
    }
}

impl SqliteWriterHandle {
    /// Starts a writer actor owning `store` and returns a cloneable handle.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::Io`] if the writer thread cannot be spawned.
    pub fn from_store(store: SqliteStore) -> Result<Self, SqliteError> {
        let (handle, _join) = spawn_writer(store)?;
        Ok(handle)
    }

    /// Executes `op` on the serialized writer actor and waits for its durable reply ACK.
    ///
    /// Callers MUST treat only an `Ok(_)` reply as durable authorization (for example before
    /// dispatching a `T2` external tool call).
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::WriterStopped`] if the writer actor has stopped or panicked,
    /// otherwise propagates the closure error.
    pub fn exec<T, F>(&self, op: F) -> Result<T, SqliteError>
    where
        F: FnOnce(&mut SqliteStore) -> Result<T, SqliteError> + Send + 'static,
        T: Send + 'static,
    {
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel::<Result<T, SqliteError>>(1);
        let job: WriteJob = Box::new(move |store| {
            let result = op(store);
            let _ = reply_tx.send(result);
        });
        {
            let mut state = self
                .shared
                .state
                .lock()
                .map_err(|_| SqliteError::WriterStopped)?;
            while state.jobs.len() >= MAX_SQLITE_WRITER_QUEUE
                && !state.stopped
                && !state.shutting_down
            {
                state = self
                    .shared
                    .notify_space
                    .wait(state)
                    .map_err(|_| SqliteError::WriterStopped)?;
            }
            if state.stopped || state.shutting_down {
                return Err(SqliteError::WriterStopped);
            }
            state.jobs.push_back(job);
            self.shared.notify_worker.notify_one();
        }
        reply_rx.recv().unwrap_or_else(|_| {
            self.shared.mark_stopped_and_wake_all();
            Err(SqliteError::WriterStopped)
        })
    }

    /// Enqueues a lease release without blocking the caller on a full job queue (`GRB-3`).
    ///
    /// Always acquires the same queue mutex as the worker loop, eliminating any lost-drain or
    /// shutdown race. Returns `true` if directly accepted into the job queue; returns `false` if
    /// deferred into the bounded `pending_releases` slot or if the writer has stopped.
    #[must_use]
    pub fn try_release_lease(&self, lease_id: String, owner: LeaseOwner) -> bool {
        let Ok(mut state) = self.shared.state.lock() else {
            return false;
        };
        if state.stopped {
            tracing::warn!(
                lease_id = %lease_id,
                "sqlite writer stopped before lease release; relying on startup stale-lease reclaim"
            );
            return false;
        }
        if !state.shutting_down && state.jobs.len() < MAX_SQLITE_WRITER_QUEUE {
            let lid = lease_id;
            let own = owner;
            let job: WriteJob = Box::new(move |store| {
                if let Err(err) = store.release_lease(&lid, &own) {
                    tracing::warn!(
                        error = %err,
                        lease_id = %lid,
                        "lease release failed on sqlite writer actor"
                    );
                }
            });
            state.jobs.push_back(job);
            self.shared.notify_worker.notify_one();
            return true;
        }
        tracing::warn!(
            lease_id = %lease_id,
            "sqlite writer queue full or draining; deferring lease release to pending slot"
        );
        let _ = state.enqueue_pending_release(lease_id, owner);
        self.shared.notify_worker.notify_one();
        false
    }

    /// Returns `true` if the writer actor has stopped or panicked.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        match self.shared.state.lock() {
            Ok(state) => state.stopped,
            Err(_) => true,
        }
    }

    /// Number of deferred lease releases currently waiting to be drained.
    #[must_use]
    pub fn pending_release_count(&self) -> usize {
        self.shared
            .state
            .lock()
            .map_or(0, |state| state.pending_releases.len())
    }

    /// Number of queued jobs currently waiting in the bounded actor queue.
    #[cfg(test)]
    #[must_use]
    pub fn queue_len(&self) -> usize {
        self.shared.state.lock().map_or(0, |state| state.jobs.len())
    }
}

/// Owns the dedicated background OS thread driving one [`SqliteStore`] connection.
pub struct SqliteWriter {
    handle: SqliteWriterHandle,
    join: Option<JoinHandle<()>>,
}

impl SqliteWriter {
    /// Spawns the single dedicated writer thread owning `store`.
    ///
    /// # Errors
    ///
    /// Returns [`SqliteError::Io`] if the thread cannot be spawned.
    pub fn start(store: SqliteStore) -> Result<Self, SqliteError> {
        let (handle, join) = spawn_writer(store)?;
        Ok(Self {
            handle,
            join: Some(join),
        })
    }

    /// Returns a cloneable handle sharing this writer actor.
    #[must_use]
    pub fn handle(&self) -> SqliteWriterHandle {
        self.handle.clone()
    }

    /// Closes the actor queue, drains pending jobs and deferred lease releases, and joins the
    /// writer thread cleanly.
    pub fn shutdown(mut self) {
        self.close_and_join();
    }

    fn close_and_join(&mut self) {
        if let Ok(mut state) = self.handle.shared.state.lock() {
            state.shutting_down = true;
        }
        self.handle.shared.notify_worker.notify_all();
        self.handle.shared.notify_space.notify_all();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for SqliteWriter {
    fn drop(&mut self) {
        self.close_and_join();
    }
}
