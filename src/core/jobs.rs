//! Background job runner (UE-327): blocking work off the UI thread.
//!
//! Index builds, test discovery, `git status` and friends must never run
//! on the frame path — a slow disk or a hung subprocess would freeze both
//! surfaces. [`JobRunner`] is the one shared way to move that work off
//! the UI thread: the owning surface (coordinator wires it into `app.rs`)
//! submits a closure, keeps rendering, and calls [`JobRunner::poll`] once
//! per frame/tick to collect whatever finished.
//!
//! # Model
//!
//! * **Thread per job, bounded in flight.** Each accepted job runs on its
//!   own `std::thread` and reports back over an `mpsc` channel. At most
//!   `capacity` jobs run at once (default [`DEFAULT_CAPACITY`]); there is
//!   no internal work queue to grow without bound. A submission beyond
//!   capacity is *rejected*: it still gets a [`JobId`], and the next
//!   [`poll`](JobRunner::poll) delivers it as a [`JobDone`] whose result
//!   is an `Err` explaining the queue was full and the job never started.
//!   Callers that would rather retry than see an error check
//!   [`running_count`](JobRunner::running_count) /
//!   [`is_idle`](JobRunner::is_idle) before submitting.
//! * **Per-job timeout reporting.** A job that runs past its timeout is
//!   reported by `poll` at the deadline as a timed-out [`JobDone`]
//!   (`timed_out == true`, result `Err`). Threads cannot be killed in
//!   safe Rust, so the job keeps running in the background and keeps
//!   occupying its capacity slot until it actually finishes; its late
//!   result is then discarded silently (never delivered twice). This is
//!   why the work itself should still be internally bounded where it can
//!   hang — e.g. `core::scm` kills git after 10s — the timeout here is
//!   the UI's guarantee of an answer, not a cancellation mechanism.
//! * **Panics are results.** A panicking closure is caught and delivered
//!   as an `Err` naming the job, never propagated into the UI thread and
//!   never leaked as a silently-dead slot.
//! * **String in, string out.** Jobs return `Result<String, String>` —
//!   the same human-readable convention as the rest of `core` — so a
//!   surface can drop the `Ok` payload into a status line or parse it,
//!   and show the `Err` verbatim. Structured payloads belong in the
//!   closure's own captured channel if a caller ever needs them.
//!
//! # Ownership
//!
//! `JobRunner` is owned by one surface and driven from its UI thread:
//! `submit`/`poll` take `&mut self`, so no locking is needed or offered.
//! Dropping the runner does not cancel running jobs; they finish detached
//! and their results are discarded.
//!
//! ```ignore
//! let mut jobs = JobRunner::new();
//! let id = jobs.submit("git status", move || {
//!     crate::core::scm::status(&root).map(|s| s.summary())
//! });
//! // …each frame:
//! for done in jobs.poll() {
//!     match done.result {
//!         Ok(summary) => status_line = summary,
//!         Err(e) => notify(e),
//!     }
//! }
//! ```

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// Default maximum number of jobs running at once.
///
/// The intended load is a handful of concurrent background tasks (index
/// build + git status + test discovery), so 8 leaves headroom without
/// letting a submit-happy caller spawn unbounded threads.
pub const DEFAULT_CAPACITY: usize = 8;

/// Default per-job timeout applied by [`JobRunner::submit`].
///
/// Generous on purpose: a full workspace index on a slow disk may
/// legitimately take a minute, and the timeout only controls when the UI
/// is told "this is taking too long" — the job itself is not killed.
/// Callers with a tighter expectation (git status) pass their own via
/// [`JobRunner::submit_with_timeout`].
pub const DEFAULT_JOB_TIMEOUT: Duration = Duration::from_secs(120);

/// Identifier of one submitted job, unique within its [`JobRunner`] and
/// monotonically increasing in submission order (rejected submissions
/// included). Displayed as `#<n>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(u64);

impl JobId {
    /// The raw sequence number (starts at 1 for a fresh runner).
    pub fn get(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// A job that has reached a reportable end state, delivered by
/// [`JobRunner::poll`]. Each submitted [`JobId`] is delivered exactly
/// once: on completion, on timeout, or on capacity rejection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobDone {
    /// The id returned by `submit` for this job.
    pub id: JobId,
    /// The name given at submission (for status lines / notifications).
    pub name: String,
    /// `Ok(payload)` from the closure, or `Err(message)` for a closure
    /// error, a panic, a timeout, or a capacity rejection. Messages are
    /// human-readable and safe to show verbatim.
    pub result: Result<String, String>,
    /// Wall time from submission to completion. For a timeout this is
    /// (approximately) the timeout; for a capacity rejection, zero.
    pub elapsed: Duration,
    /// True iff this delivery is a timeout report: the job exceeded its
    /// timeout and may still be running in the background (its eventual
    /// result will be discarded). False for completions and rejections.
    pub timed_out: bool,
}

/// Snapshot of one currently-running job, for status-bar display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobInfo {
    /// The job's id.
    pub id: JobId,
    /// The name given at submission.
    pub name: String,
    /// How long the job has been running so far.
    pub elapsed: Duration,
    /// True if the job already exceeded its timeout and was reported via
    /// `poll`; it still occupies a capacity slot until it finishes.
    pub timed_out: bool,
}

/// Bookkeeping for a job whose thread has not yet reported back.
struct RunningJob {
    name: String,
    started: Instant,
    timeout: Option<Duration>,
    /// A timeout `JobDone` was already delivered; discard the real result.
    timeout_reported: bool,
}

/// Message a worker thread sends when its closure returns (or panics).
struct Finished {
    id: JobId,
    result: Result<String, String>,
    elapsed: Duration,
}

/// Background job runner; see the module docs for the model.
///
/// Construct with [`JobRunner::new`] (defaults), [`JobRunner::with_capacity`],
/// or [`JobRunner::with_limits`], store it in the surface's app state,
/// `submit` work, and `poll` once per frame.
pub struct JobRunner {
    capacity: usize,
    default_timeout: Option<Duration>,
    next_id: u64,
    running: HashMap<JobId, RunningJob>,
    /// Capacity rejections waiting for the next `poll`.
    rejected: Vec<JobDone>,
    tx: Sender<Finished>,
    rx: Receiver<Finished>,
}

impl Default for JobRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl JobRunner {
    /// A runner with [`DEFAULT_CAPACITY`] and [`DEFAULT_JOB_TIMEOUT`].
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_CAPACITY, Some(DEFAULT_JOB_TIMEOUT))
    }

    /// A runner with the given in-flight capacity (clamped to at least 1)
    /// and the default per-job timeout.
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_limits(capacity, Some(DEFAULT_JOB_TIMEOUT))
    }

    /// A runner with explicit limits. `capacity` is clamped to at least 1;
    /// `default_timeout: None` means jobs submitted via
    /// [`submit`](Self::submit) never time out (per-job timeouts still
    /// apply where given).
    pub fn with_limits(capacity: usize, default_timeout: Option<Duration>) -> Self {
        let (tx, rx) = mpsc::channel();
        JobRunner {
            capacity: capacity.max(1),
            default_timeout,
            next_id: 1,
            running: HashMap::new(),
            rejected: Vec::new(),
            tx,
            rx,
        }
    }

    /// The maximum number of jobs that may run at once.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Submit `job` under `name` with the runner's default timeout.
    ///
    /// Returns immediately; the closure runs on a background thread. If
    /// the runner is already at capacity the job is not started and the
    /// next [`poll`](Self::poll) delivers an `Err` for the returned id
    /// (see module docs).
    pub fn submit<F>(&mut self, name: impl Into<String>, job: F) -> JobId
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        let timeout = self.default_timeout;
        self.submit_with_timeout(name, timeout, job)
    }

    /// Submit `job` under `name` with an explicit timeout
    /// (`None` = never time out; `Some(Duration::ZERO)` = report a
    /// timeout at the next `poll` unless the job already finished).
    ///
    /// Timeout semantics are reporting-only — the thread is not killed —
    /// as documented at the top of this module.
    pub fn submit_with_timeout<F>(
        &mut self,
        name: impl Into<String>,
        timeout: Option<Duration>,
        job: F,
    ) -> JobId
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        let id = JobId(self.next_id);
        self.next_id += 1;
        let name = name.into();

        if self.running.len() >= self.capacity {
            self.rejected.push(JobDone {
                id,
                result: Err(format!(
                    "job queue full ({} job(s) already running); '{name}' was not started",
                    self.capacity
                )),
                name,
                elapsed: Duration::ZERO,
                timed_out: false,
            });
            return id;
        }

        self.running.insert(
            id,
            RunningJob {
                name: name.clone(),
                started: Instant::now(),
                timeout,
                timeout_reported: false,
            },
        );

        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = match catch_unwind(AssertUnwindSafe(job)) {
                Ok(result) => result,
                Err(payload) => Err(format!(
                    "job '{name}' panicked: {}",
                    panic_message(&payload)
                )),
            };
            // A failed send means the runner was dropped; the result is
            // discarded by design (dropping never cancels a job).
            let _ = tx.send(Finished {
                id,
                result,
                elapsed: started.elapsed(),
            });
        });
        id
    }

    /// Collect every job that finished, timed out, or was rejected since
    /// the last `poll`, ordered by [`JobId`]. Never blocks; call once per
    /// frame/tick. Returns an empty vec when nothing is reportable.
    ///
    /// Completions are drained before timeouts are checked, so a job that
    /// finished just past its deadline still delivers its real result if
    /// it beat this `poll`.
    pub fn poll(&mut self) -> Vec<JobDone> {
        let mut done = std::mem::take(&mut self.rejected);

        while let Ok(finished) = self.rx.try_recv() {
            if let Some(job) = self.running.remove(&finished.id) {
                if !job.timeout_reported {
                    done.push(JobDone {
                        id: finished.id,
                        name: job.name,
                        result: finished.result,
                        elapsed: finished.elapsed,
                        timed_out: false,
                    });
                }
                // else: timeout already delivered; discard the late result.
            }
            // A finish for an unknown id cannot happen (ids are only
            // removed here), but ignoring it keeps poll total.
        }

        let now = Instant::now();
        for (id, job) in self.running.iter_mut() {
            if job.timeout_reported {
                continue;
            }
            if let Some(timeout) = job.timeout {
                let elapsed = now.duration_since(job.started);
                if elapsed >= timeout {
                    job.timeout_reported = true;
                    done.push(JobDone {
                        id: *id,
                        name: job.name.clone(),
                        result: Err(format!(
                            "job '{}' timed out after {timeout:?} \
                             (still running in the background; its result will be discarded)",
                            job.name
                        )),
                        elapsed,
                        timed_out: true,
                    });
                }
            }
        }

        done.sort_by_key(|d| d.id);
        done
    }

    /// Number of jobs whose threads are still running, including any
    /// that already timed out and were reported. This is the count that
    /// capacity is measured against.
    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    /// True when no job threads are running (a subsequent `submit` is
    /// guaranteed to be accepted, capacity being at least 1).
    pub fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    /// True while the thread for `id` is still running — including after
    /// a timeout report, until it actually finishes. False for unknown,
    /// rejected, and finished ids. Note a finished-but-not-yet-polled job
    /// still reads as running until the next [`poll`](Self::poll) drains
    /// it, which is the same moment its [`JobDone`] is delivered.
    pub fn is_running(&self, id: JobId) -> bool {
        self.running.contains_key(&id)
    }

    /// Snapshots of all running jobs, ordered by [`JobId`], for a
    /// status-bar "working…" indicator.
    pub fn running(&self) -> Vec<JobInfo> {
        let now = Instant::now();
        let mut infos: Vec<JobInfo> = self
            .running
            .iter()
            .map(|(id, job)| JobInfo {
                id: *id,
                name: job.name.clone(),
                elapsed: now.duration_since(job.started),
                timed_out: job.timeout_reported,
            })
            .collect();
        infos.sort_by_key(|i| i.id);
        infos
    }
}

/// Best-effort human-readable text from a panic payload.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as test_mpsc;

    /// Poll until at least one job is delivered or `limit` passes.
    fn wait_for_done(runner: &mut JobRunner, limit: Duration) -> Vec<JobDone> {
        let deadline = Instant::now() + limit;
        loop {
            let done = runner.poll();
            if !done.is_empty() || Instant::now() >= deadline {
                return done;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Poll until the runner is idle (all threads reported) or `limit`.
    fn wait_until_idle(runner: &mut JobRunner, limit: Duration) {
        let deadline = Instant::now() + limit;
        while !runner.is_idle() && Instant::now() < deadline {
            let _ = runner.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn defaults_are_sane() {
        let runner = JobRunner::new();
        assert_eq!(runner.capacity(), DEFAULT_CAPACITY);
        assert!(runner.is_idle());
        assert_eq!(runner.running_count(), 0);
        assert_eq!(JobRunner::with_capacity(0).capacity(), 1);
    }

    #[test]
    fn ok_and_err_results_are_delivered_with_names() {
        let mut runner = JobRunner::new();
        let ok_id = runner.submit("index build", || Ok("indexed 42 files".to_string()));
        let err_id = runner.submit("git status", || Err("not a repository".to_string()));
        assert_ne!(ok_id, err_id);
        assert!(err_id > ok_id, "ids increase in submission order");

        let mut all = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while all.len() < 2 && Instant::now() < deadline {
            all.extend(runner.poll());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(all.len(), 2);
        let ok = all.iter().find(|d| d.id == ok_id).unwrap();
        assert_eq!(ok.name, "index build");
        assert_eq!(ok.result.as_deref(), Ok("indexed 42 files"));
        assert!(!ok.timed_out);
        let err = all.iter().find(|d| d.id == err_id).unwrap();
        assert_eq!(err.name, "git status");
        assert_eq!(err.result.as_deref(), Err("not a repository"));
        assert!(runner.is_idle());
        // Exactly-once delivery: nothing more arrives.
        assert!(runner.poll().is_empty());
    }

    #[test]
    fn running_state_is_visible_while_job_blocks() {
        let mut runner = JobRunner::new();
        let (gate_tx, gate_rx) = test_mpsc::channel::<()>();
        let id = runner.submit("test discovery", move || {
            let _ = gate_rx.recv();
            Ok("3 tests".to_string())
        });
        assert_eq!(runner.running_count(), 1);
        assert!(runner.is_running(id));
        assert!(!runner.is_idle());
        let infos = runner.running();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].id, id);
        assert_eq!(infos[0].name, "test discovery");
        assert!(!infos[0].timed_out);
        assert!(runner.poll().is_empty(), "blocked job must not report");

        gate_tx.send(()).unwrap();
        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].result.as_deref(), Ok("3 tests"));
        assert!(!runner.is_running(id));
        assert!(runner.is_idle());
    }

    #[test]
    fn capacity_rejection_is_reported_via_poll() {
        let mut runner = JobRunner::with_capacity(1);
        let (gate_tx, gate_rx) = test_mpsc::channel::<()>();
        let first = runner.submit("index build", move || {
            let _ = gate_rx.recv();
            Ok("done".to_string())
        });
        let rejected = runner.submit("git status", || Ok("never runs".to_string()));

        let done = runner.poll();
        assert_eq!(done.len(), 1, "only the rejection is reportable: {done:?}");
        assert_eq!(done[0].id, rejected);
        assert_eq!(done[0].name, "git status");
        assert!(!done[0].timed_out);
        assert_eq!(done[0].elapsed, Duration::ZERO);
        let err = done[0].result.as_ref().unwrap_err();
        assert!(err.contains("job queue full"), "error was {err:?}");
        assert!(err.contains("was not started"), "error was {err:?}");
        assert_eq!(runner.running_count(), 1, "rejection takes no slot");

        gate_tx.send(()).unwrap();
        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, first);
        assert_eq!(done[0].result.as_deref(), Ok("done"));
        assert!(runner.is_idle());
    }

    #[test]
    fn timeout_is_reported_at_deadline_and_late_result_discarded() {
        let mut runner = JobRunner::new();
        let id = runner.submit_with_timeout("index build", Some(Duration::from_millis(20)), || {
            std::thread::sleep(Duration::from_millis(300));
            Ok("too late".to_string())
        });

        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, id);
        assert!(done[0].timed_out);
        let err = done[0].result.as_ref().unwrap_err();
        assert!(err.contains("timed out"), "error was {err:?}");
        assert!(err.contains("index build"), "error was {err:?}");
        // Thread cannot be killed: it still occupies its slot.
        assert_eq!(runner.running_count(), 1);
        assert!(runner.is_running(id));
        assert!(runner.running()[0].timed_out);
        // Timeout is reported exactly once, not on every poll.
        assert!(runner.poll().is_empty());

        wait_until_idle(&mut runner, Duration::from_secs(5));
        assert!(runner.is_idle(), "slot freed once the thread finished");
        assert!(
            runner.poll().is_empty(),
            "late result must be discarded, not delivered twice"
        );
    }

    #[test]
    fn no_timeout_means_no_timeout_report() {
        let mut runner = JobRunner::with_limits(2, None);
        let id = runner.submit("slow but unbounded", || {
            std::thread::sleep(Duration::from_millis(60));
            Ok("finished".to_string())
        });
        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, id);
        assert!(!done[0].timed_out);
        assert_eq!(done[0].result.as_deref(), Ok("finished"));
        assert!(done[0].elapsed >= Duration::from_millis(50));
    }

    #[test]
    fn panicking_job_is_an_err_not_a_dead_slot() {
        let mut runner = JobRunner::new();
        let id = runner.submit("test discovery", || -> Result<String, String> {
            panic!("parser exploded");
        });
        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, id);
        let err = done[0].result.as_ref().unwrap_err();
        assert!(err.contains("panicked"), "error was {err:?}");
        assert!(err.contains("parser exploded"), "error was {err:?}");
        assert!(runner.is_idle(), "panicked job frees its slot");
    }

    #[test]
    fn poll_on_fresh_runner_is_empty_and_ids_display() {
        let mut runner = JobRunner::default();
        assert!(runner.poll().is_empty());
        let id = runner.submit("git status", || Ok("clean".to_string()));
        assert_eq!(id.get(), 1);
        assert_eq!(id.to_string(), "#1");
        let done = wait_for_done(&mut runner, Duration::from_secs(5));
        assert_eq!(done[0].result.as_deref(), Ok("clean"));
    }
}
