//! A writer can return while packing a sparse refresh. Join only our own
//! publisher for this canonical lock directory, never an external writer.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
    thread::JoinHandle,
};

type Job = Mutex<Option<JoinHandle<()>>>;
static JOBS: LazyLock<Mutex<HashMap<PathBuf, Weak<Job>>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
pub(crate) struct Publication(Option<Arc<Job>>);
impl Publication {
    pub(crate) fn new(state: &Path, worker: JoinHandle<()>) -> Self {
        let job = Arc::new(Mutex::new(Some(worker)));
        let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
        jobs.retain(|_, v| v.strong_count() > 0);
        jobs.insert(state.to_owned(), Arc::downgrade(&job));
        Self(Some(job))
    }

    pub(crate) fn wait_for(state: &Path) {
        let job = JOBS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(state)
            .and_then(Weak::upgrade);
        if let Some(job) = job {
            Self::join(&job);
        }
    }

    fn join(job: &Job) {
        // Hold only this job's mutex through join so concurrent waiters
        // cannot see an empty handle before the file lock is released.
        let mut guard = job.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = guard.take() {
            // On failure the stamped cache is disposable. Readers use SQLite.
            let _ = worker.join();
        }
    }

    pub(crate) fn finish(&self) {
        if let Some(job) = &self.0 {
            Self::join(job);
        }
    }
}
impl Drop for Publication {
    fn drop(&mut self) {
        self.finish();
    }
}
