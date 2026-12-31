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

struct Queue<'a, R> {
    start: usize,
    slots: &'a mut [Option<R>],
}

impl<'a, R> Queue<'a, R> {
    // Amortize locking on large queues, but leave the tail stealable.
    fn take(&mut self, steal: bool) -> Option<(usize, &'a mut [Option<R>])> {
        let len = self.slots.len();
        if len == 0 {
            return None;
        }
        let size = (len / 8).clamp(1, 8);
        let slots = std::mem::take(&mut self.slots);
        if steal {
            let (rest, batch) = slots.split_at_mut(len - size);
            self.slots = rest;
            Some((self.start + len - size, batch))
        } else {
            let (batch, rest) = slots.split_at_mut(size);
            self.slots = rest;
            let start = self.start;
            self.start += size;
            Some((start, batch))
        }
    }
}

fn steal<'a, R>(
    queues: &[Mutex<Queue<'a, R>>],
    owner: usize,
    cursor: &mut usize,
) -> Option<(usize, &'a mut [Option<R>])> {
    let mut busy = false;
    for _ in 0..queues.len() {
        let index = *cursor;
        *cursor = (index + 1) % queues.len();
        if index == owner {
            continue;
        }
        match queues[index].try_lock() {
            Ok(mut queue) => {
                if let Some(batch) = queue.take(true) {
                    return Some(batch);
                }
            }
            Err(_) => busy = true,
        }
    }
    // A busy queue can belong to a worker that never started. Confirm
    // exhaustion before exiting. Queues only shrink, so one pass suffices.
    if busy {
        return queues.iter().find_map(|q| q.lock().unwrap().take(true));
    }
    None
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
    if workers <= 1 || helpers.load(Ordering::Relaxed) >= limit - 1 {
        return (0..count).map(task).collect();
    }
    let mut slots: Vec<Option<R>> = (0..count).map(|_| None).collect();
    let mut rest = slots.as_mut_slice();
    let mut queues = Vec::with_capacity(workers);
    for i in 0..workers {
        let start = count - rest.len();
        let size = rest.len().div_ceil(workers - i);
        let (chunk, tail) = rest.split_at_mut(size);
        queues.push(Mutex::new(Queue {
            start,
            slots: chunk,
        }));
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
            let mut cursor = (owner + 1) % workers;
            while !stopped.load(Ordering::Relaxed) {
                let own = local.lock().unwrap().take(false);
                let Some((start, batch)) = own.or_else(|| steal(&queues, owner, &mut cursor))
                else {
                    break;
                };
                pending.fetch_sub(batch.len(), Ordering::Relaxed);
                for (offset, slot) in batch.iter_mut().enumerate() {
                    if stopped.load(Ordering::Relaxed) {
                        return;
                    }
                    *slot = Some(task(start + offset));
                }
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

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn thieves_rotate_and_leave_a_small_tail_divisible() {
        let mut slots = [None::<usize>; 240];
        let queues: Vec<_> = slots
            .chunks_mut(80)
            .enumerate()
            .map(|(i, slots)| {
                Mutex::new(Queue {
                    start: i * 80,
                    slots,
                })
            })
            .collect();
        // A thief should skip a locked victim when another queue is ready.
        let busy = queues[0].lock().unwrap();
        let mut cursor = 0;
        let (start, _) = steal(&queues, 1, &mut cursor).unwrap();
        assert_eq!(start, 232);
        drop(busy);
        for expected in [72, 152, 64, 144] {
            let (start, batch) = steal(&queues, 2, &mut cursor).unwrap();
            assert_eq!((start, batch.len()), (expected, 8));
        }
        let mut queue = queues[0].lock().unwrap();
        while queue.slots.len() > 8 {
            queue.take(false).unwrap();
        }
        assert_eq!(queue.take(true).unwrap().1.len(), 1);
    }
}
