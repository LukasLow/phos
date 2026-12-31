//! Scoped work stealing for finite batches of independent CPU tasks.
//! Tasks run to completion. They must never wait for another task in the batch.
//! No executor thread or borrowed input outlives the call.
use std::{sync::Mutex, thread};

/// The caller participates in the worker budget. Preserve input order without
/// sorting or locking the output: each queued job owns its unique result slot.
pub(crate) fn map<R: Send>(
    count: usize,
    workers: usize,
    task: impl Fn(usize) -> R + Sync,
) -> Vec<R> {
    let workers = workers.min(count);
    if workers <= 1 {
        return (0..count).map(task).collect();
    }
    let mut slots: Vec<Option<R>> = (0..count).map(|_| None).collect();
    let width = count.div_ceil(workers);
    let queues: Vec<_> = slots
        .chunks_mut(width)
        .enumerate()
        .map(|(i, chunk)| Mutex::new((i * width..i * width + chunk.len()).zip(chunk)))
        .collect();

    let run = |owner: usize| {
        let local = &queues[owner];
        loop {
            // Drop the guard before executing user code or visiting a victim.
            let own = local.lock().unwrap().next();
            let job = own.or_else(|| {
                (1..queues.len()).find_map(|offset| {
                    let victim = (owner + offset) % queues.len();
                    queues[victim].lock().unwrap().next_back()
                })
            });
            let Some((index, slot)) = job else { break };
            *slot = Some(task(index));
        }
    };
    thread::scope(|scope| {
        for i in 1..queues.len() {
            // Unstarted queues are still available to the other workers.
            if thread::Builder::new()
                .spawn_scoped(scope, move || run(i))
                .is_err()
            {
                break;
            }
        }
        run(0);
    });
    slots.into_iter().map(Option::unwrap).collect()
}

#[cfg(test)]
mod tests;
