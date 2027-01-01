//! The thread that uses the database, so that nobody waits for it.

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use super::{Store, StoreError};
use crate::debug::debug_name_only;

type Job = Box<dyn FnOnce(Result<&mut Store, StoreError>) + Send>;

/// Owns the [`Store`] on a thread of its own and runs jobs there in order.
pub struct StoreWorker {
    // Both are `Some` until the worker is dropped.
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

debug_name_only!(StoreWorker);

impl StoreWorker {
    /// Starts the thread; the database is opened for the first job.
    ///
    /// If it cannot be opened, that job gets the error and the next one tries
    /// again, so each failure is reported and a passing one is recovered from.
    #[must_use]
    pub fn start(path: PathBuf) -> StoreWorker {
        let (jobs, queue) = mpsc::channel::<Job>();
        let thread = thread::spawn(move || {
            let mut store = None;
            for job in queue {
                job(match &mut store {
                    Some(store) => Ok(store),
                    closed @ None => Store::open(&path).map(|opened| closed.insert(opened)),
                });
            }
        });
        Self {
            jobs: Some(jobs),
            thread: Some(thread),
        }
    }

    /// Queues `job`; `done` then receives its result on the worker thread.
    pub fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
        done: impl FnOnce(Result<T, StoreError>) + Send + 'static,
    ) {
        self.send(Box::new(move |store| done(store.and_then(job))));
    }

    /// Waits until the jobs queued so far are done.
    pub fn flush(&self) {
        let (reached, wait) = mpsc::channel();
        self.send(Box::new(move |_| {
            // Fails only if nobody is waiting any more.
            let _ = reached.send(());
        }));
        // Fails only if the thread has stopped. `send` reports that, unless a job queued before
        // this one has just panicked, which prints a message of its own.
        let _ = wait.recv();
    }

    fn send(&self, job: Job) {
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok());
        if !sent {
            eprintln!("Micropop's storage thread has stopped");
        }
    }
}

impl Drop for StoreWorker {
    fn drop(&mut self) {
        // Closing the channel lets the thread finish the queue and end.
        self.jobs = None;
        if self
            .thread
            .take()
            .is_some_and(|thread| thread.join().is_err())
        {
            eprintln!("Micropop's storage thread stopped unexpectedly");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, UNIX_EPOCH};

    use super::super::tests::scratch;
    use super::super::{About, DictationEntry, Entry, Kind};
    use super::*;
    use crate::dictation::Status;
    use crate::settings::Settings;

    #[test]
    fn worker_jobs_run_in_order_off_the_calling_thread() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let (results, received) = mpsc::channel();
        for n in 0..3 {
            let results = results.clone();
            worker.run(
                move |store| store.create_dictation(n, "x"),
                move |id| results.send((id.unwrap(), thread::current().id())).unwrap(),
            );
        }

        for expected in 1..=3 {
            let (id, thread_id) = received.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(id, expected);
            assert_ne!(thread_id, thread::current().id());
        }
    }

    /// Queues a job slow enough to still be running when the caller carries on.
    fn run_slow_job(worker: &StoreWorker) -> Arc<AtomicBool> {
        let finished = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&finished);
        worker.run(
            |_| {
                thread::sleep(Duration::from_millis(50));
                Ok(())
            },
            move |_| flag.store(true, Ordering::SeqCst),
        );
        finished
    }

    #[test]
    fn flush_waits_for_queued_jobs() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let finished = run_slow_job(&worker);

        worker.flush();

        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn dropping_the_worker_finishes_queued_jobs() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path);
        let finished = run_slow_job(&worker);

        drop(worker);

        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn a_database_that_cannot_open_fails_every_job_until_it_can() {
        let (_dir, path) = scratch();
        let folder = path.parent().unwrap();
        fs::write(folder, "a file where the folder belongs").unwrap();
        let worker = StoreWorker::start(path.clone());
        let (results, received) = mpsc::channel();
        let load = || {
            let results = results.clone();
            worker.run(Store::load_settings, move |result| {
                results.send(result).unwrap();
            });
            received.recv_timeout(Duration::from_secs(5)).unwrap()
        };

        assert!(matches!(load(), Err(StoreError::Io(_))));
        assert!(matches!(load(), Err(StoreError::Io(_))));
        fs::remove_file(folder).unwrap();
        assert_eq!(load().unwrap(), Settings::default());
    }

    /// Queues a write of `entry` that must succeed.
    fn queue(
        worker: &StoreWorker,
        entry: &DictationEntry,
        write: impl FnOnce(&DictationEntry, &mut Store) -> Result<(), StoreError> + Send + 'static,
    ) {
        let entry = entry.clone();
        worker.run(
            move |store| write(&entry, store),
            |written| written.unwrap(),
        );
    }

    /// Every finished entry once the worker is done, newest first.
    fn finished_entries(worker: StoreWorker, path: &Path) -> Vec<Entry> {
        drop(worker);
        Store::open(path)
            .unwrap()
            .page(Some(Kind::Dictation), 0)
            .unwrap()
            .entries
    }

    #[test]
    fn saves_queued_before_the_entry_exists_reach_the_same_entry_in_order() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path.clone());
        let entry = DictationEntry::new(UNIX_EPOCH + Duration::from_millis(1_234));
        run_slow_job(&worker);

        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one", Status::InProgress)
        });
        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one two", Status::InProgress)
        });
        queue(&worker, &entry, |entry, store| {
            entry.save(store, "one two three", Status::Completed)
        });

        let entries = finished_entries(worker, &path);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "one two three");
        assert_eq!(entries[0].about, About::Dictation(Status::Completed));
        assert_eq!(entries[0].created_ms, 1_234);
    }

    #[test]
    fn a_discard_queued_before_the_entry_exists_removes_it() {
        let (_dir, path) = scratch();
        let worker = StoreWorker::start(path.clone());
        let entry = DictationEntry::new(UNIX_EPOCH);
        run_slow_job(&worker);

        queue(&worker, &entry, |entry, store| {
            entry.save(store, "uh", Status::Canceled)
        });
        queue(&worker, &entry, DictationEntry::discard);
        queue(&worker, &entry, DictationEntry::discard);

        assert_eq!(finished_entries(worker, &path), []);
    }
}
