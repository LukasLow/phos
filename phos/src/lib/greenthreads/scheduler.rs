//! Scoped work stealing for finite batches of independent CPU tasks.
//! Tasks run to completion. They must never wait for another task in the batch.
//! No executor thread or borrowed input outlives the call.
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

// All batches in this process share helper slots. An existing caller always
// makes progress inline, including when a task starts a nested batch.
static HELPERS: AtomicUsize = AtomicUsize::new(0);

struct Permit<'a>(&'a AtomicUsize);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Query the current CPU allowance for each batch, including container limits.
pub(crate) fn map<R: Send>(count: usize, task: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let available = thread::available_parallelism().map_or(1, usize::from);
    map_with_limit(count, available, task)
}

/// The caller participates in the worker budget. Preserve input order without
/// sorting or locking the output: each queued job owns its unique result slot.
pub(crate) fn map_with_limit<R: Send>(
    count: usize,
    workers: usize,
    task: impl Fn(usize) -> R + Sync,
) -> Vec<R> {
    schedule(count, workers, &HELPERS, task)
}

pub(super) fn schedule<R: Send>(
    count: usize,
    limit: usize,
    helpers: &AtomicUsize,
    task: impl Fn(usize) -> R + Sync,
) -> Vec<R> {
    // Limits of zero or one explicitly request caller-only execution.
    let workers = count.min(limit);
    if workers <= 1 {
        return (0..count).map(task).collect();
    }
    let mut slots: Vec<Option<R>> = (0..count).map(|_| None).collect();
    let mut rest = slots.as_mut_slice();
    let mut queues = Vec::with_capacity(workers);
    for i in 0..workers {
        let start = count - rest.len();
        let size = rest.len().div_ceil(workers - i);
        let (chunk, tail) = rest.split_at_mut(size);
        queues.push(Mutex::new((start..start + size).zip(chunk)));
        rest = tail;
    }
    // This counter only guides thread creation. Queue ownership determines
    // correctness, including when a thread cannot be created.
    let pending = AtomicUsize::new(count);
    let stopped = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let run = |owner: usize| {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let local = &queues[owner];
            while !stopped.load(Ordering::Relaxed) {
                // Drop the guard before executing user code or visiting a victim.
                let own = local.lock().unwrap().next();
                let job = own.or_else(|| {
                    (1..queues.len()).find_map(|offset| {
                        let victim = (owner + offset) % queues.len();
                        queues[victim].lock().unwrap().next_back()
                    })
                });
                let Some((index, slot)) = job else { break };
                pending.fetch_sub(1, Ordering::Relaxed);
                *slot = Some(task(index));
            }
        }));
        if let Err(payload) = outcome
            && !stopped.swap(true, Ordering::Relaxed)
        {
            *failure.lock().unwrap() = Some(payload);
        }
    };
    thread::scope(|scope| {
        for i in 1..queues.len() {
            // Earlier workers may already have drained other queues during
            // startup. The caller can handle the last unclaimed job.
            if stopped.load(Ordering::Relaxed) || pending.load(Ordering::Relaxed) <= 1 {
                break;
            }
            if helpers
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < limit - 1).then_some(n + 1)
                })
                .is_err()
            {
                break;
            }
            // Dropping the closure also releases the slot on spawn failure.
            let permit = Permit(helpers);
            // Unstarted queues are still available to the other workers.
            if thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let _permit = permit;
                    run(i)
                })
                .is_err()
            {
                break;
            }
        }
        run(0);
    });
    if let Some(payload) = failure.into_inner().unwrap() {
        resume_unwind(payload);
    }
    slots.into_iter().map(Option::unwrap).collect()
}
