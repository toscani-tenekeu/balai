//! Long work runs as a task in the background; the request that starts it returns at once.
//! Cancelling marks the task cancelled straight away and drops its work, which kills every
//! program it started, so nothing waits for the work to notice.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::Serialize;
use serde_json::Value;

use crate::util::{now_ms, uuid};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub title: String,
    /// waiting, running, done, failed or skipped.
    pub state: &'static str,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
}

impl Step {
    pub fn new(title: impl Into<String>) -> Self {
        Step { title: title.into(), state: "waiting", detail: None, started_at: None, finished_at: None }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    /// search, usage, cleanup, delete, packages or update.
    pub kind: &'static str,
    pub title: String,
    /// running, done, failed or cancelled.
    pub state: &'static str,
    /// False for work that must not stop halfway, such as installing packages.
    pub cancellable: bool,
    /// Why a task cannot be cancelled, shown next to it.
    pub keep: Option<String>,
    /// Progress: done out of total; total 0 means unknown.
    pub done: u64,
    pub total: u64,
    /// bytes, items or files.
    pub unit: Option<&'static str>,
    /// What the task is doing right now.
    pub now: Option<String>,
    pub steps: Vec<Step>,
    /// Recent output of the programs it runs.
    pub output: Vec<String>,
    pub message: Option<String>,
    pub errors: Vec<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// Page where the task's result is shown.
    pub link: Option<String>,
}

pub struct Init {
    pub kind: &'static str,
    pub title: String,
    pub unit: Option<&'static str>,
    pub total: u64,
    pub link: Option<&'static str>,
    pub steps: Vec<Step>,
    pub cancellable: bool,
    pub keep: Option<&'static str>,
}

impl Init {
    pub fn new(kind: &'static str, title: impl Into<String>) -> Self {
        Init { kind, title: title.into(), unit: None, total: 0, link: None, steps: Vec::new(), cancellable: true, keep: None }
    }
}

#[derive(Default)]
pub struct Outcome {
    pub message: Option<String>,
    pub result: Value,
}

pub struct Entry {
    job: Mutex<Job>,
    cancelled: AtomicBool,
    cancel: tokio::sync::watch::Sender<bool>,
    result: Mutex<Value>,
}

/// What the work of a task holds to report on itself.
pub type Handle = Arc<Entry>;

pub const CANCELLED: &str = "Cancelled.";

impl Entry {
    pub fn job(&self) -> MutexGuard<'_, Job> {
        self.job.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    /// Fails once the task is cancelled; call it between pieces of work done without awaiting.
    pub fn check(&self) -> Result<(), String> {
        if self.cancelled() { Err(CANCELLED.into()) } else { Ok(()) }
    }
    pub fn log(&self, line: &str) {
        let mut job = self.job();
        job.output.push(line.to_string());
        let len = job.output.len();
        if len > 500 {
            job.output.drain(..len - 500);
        }
    }
    pub fn snapshot(&self) -> Job {
        self.job().clone()
    }
    pub fn set_now(&self, now: Option<String>) {
        self.job().now = now;
    }
}

fn jobs() -> MutexGuard<'static, HashMap<String, Handle>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Handle>>> = OnceLock::new();
    JOBS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn start_job<F, Fut>(init: Init, work: F) -> Job
where
    F: FnOnce(Handle) -> Fut,
    Fut: Future<Output = Result<Outcome, String>> + Send + 'static,
{
    let job = Job {
        id: uuid(),
        kind: init.kind,
        title: init.title,
        state: "running",
        cancellable: init.cancellable,
        keep: init.keep.map(String::from),
        done: 0,
        total: init.total,
        unit: init.unit,
        now: None,
        steps: init.steps,
        output: Vec::new(),
        message: None,
        errors: Vec::new(),
        started_at: now_ms(),
        finished_at: None,
        link: init.link.map(String::from),
    };
    let snapshot = job.clone();
    let (cancel, mut stop) = tokio::sync::watch::channel(false);
    let entry: Handle =
        Arc::new(Entry { job: Mutex::new(job), cancelled: AtomicBool::new(false), cancel, result: Mutex::new(Value::Null) });
    jobs().insert(snapshot.id.clone(), entry.clone());
    let work = work(entry.clone());
    tokio::spawn(async move {
        let outcome = tokio::select! {
            _ = stop.wait_for(|v| *v) => return,
            outcome = work => outcome,
        };
        if entry.cancelled() {
            return;
        }
        let mut job = entry.job();
        match outcome {
            Ok(outcome) => {
                *entry.result.lock().unwrap_or_else(|e| e.into_inner()) = outcome.result;
                job.message = outcome.message;
                job.state = if job.errors.is_empty() { "done" } else { "failed" };
            }
            Err(message) => {
                job.state = "failed";
                job.message = Some(message);
            }
        }
        job.now = None;
        job.finished_at = Some(now_ms());
    });
    snapshot
}

pub fn list_jobs() -> Vec<Job> {
    let now = now_ms();
    let mut all = jobs();
    // Finished tasks stay listed for an hour.
    all.retain(|_, e| e.job().finished_at.is_none_or(|at| now - at <= 3_600_000));
    let mut list: Vec<Job> = all.values().map(|e| e.snapshot()).collect();
    list.sort_by_key(|j| std::cmp::Reverse(j.started_at));
    list
}

pub fn get_job(id: &str) -> Option<(Job, Value)> {
    let entry = jobs().get(id).cloned()?;
    let result = entry.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Some((entry.snapshot(), result))
}

pub fn running_job(kind: &str) -> Option<Job> {
    jobs().values().map(|e| e.snapshot()).find(|j| j.kind == kind && j.state == "running")
}

pub fn cancel_job(id: &str) -> (bool, String) {
    let Some(entry) = jobs().get(id).cloned() else { return (false, "This task has already finished.".into()) };
    {
        let mut job = entry.job();
        if job.state != "running" {
            return (false, "This task has already finished.".into());
        }
        if !job.cancellable {
            return (false, job.keep.clone().unwrap_or_else(|| "This task cannot be stopped.".into()));
        }
        job.state = "cancelled";
        job.message = Some(CANCELLED.into());
        job.now = None;
        job.finished_at = Some(now_ms());
        for step in &mut job.steps {
            if step.state == "running" || step.state == "waiting" {
                step.state = "skipped";
            }
        }
    }
    entry.cancelled.store(true, Ordering::Relaxed);
    let _ = entry.cancel.send(true);
    (true, CANCELLED.into())
}

pub fn clear_finished() {
    jobs().retain(|_, e| e.job().state == "running");
}

/// Runs work as one step of a task's list, keeping the step's state and timing in line with the outcome.
pub async fn step<T>(handle: &Handle, index: usize, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    handle.check()?;
    {
        let mut job = handle.job();
        let title = job.steps[index].title.clone();
        let item = &mut job.steps[index];
        item.state = "running";
        item.started_at = Some(now_ms());
        job.now = Some(title);
    }
    let outcome = work.await;
    let cancelled = handle.cancelled();
    let mut job = handle.job();
    let item = &mut job.steps[index];
    match &outcome {
        Ok(_) if !cancelled => item.state = "done",
        Err(e) if !cancelled => {
            item.state = "failed";
            item.detail = Some(e.clone());
        }
        _ => {}
    }
    item.finished_at = Some(now_ms());
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lifecycle() {
        let job = start_job(Init::new("search", "Test"), |h| async move {
            h.log("hello");
            Ok(Outcome { message: Some("ok".into()), result: serde_json::json!([1]) })
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let (done, result) = get_job(&job.id).unwrap();
        assert_eq!(done.state, "done");
        assert_eq!(done.output, ["hello"]);
        assert_eq!(result, serde_json::json!([1]));

        let slow = start_job(Init::new("usage", "Slow"), |_| async move {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            Ok(Outcome::default())
        });
        assert!(running_job("usage").is_some());
        assert!(cancel_job(&slow.id).0);
        assert_eq!(get_job(&slow.id).unwrap().0.state, "cancelled");
        assert!(!cancel_job(&slow.id).0);
    }
}
