use super::scheduler::map_with_limit as map;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{sync::Mutex, thread};

#[test]
fn ordered_exactly_once_even_with_uneven_partitions() {
    for count in [0, 1, 2, 17, 1003] {
        let calls: Vec<_> = (0..count).map(|_| AtomicUsize::new(0)).collect();
        let result = map(count, 4, |i| {
            assert_eq!(calls[i].fetch_add(1, Ordering::Relaxed), 0);
            i * 3
        });
        assert!(result.into_iter().eq((0..count).map(|i| i * 3)));
        assert!(calls.iter().all(|n| n.load(Ordering::Relaxed) == 1));
    }
}

#[test]
fn one_worker_runs_inline() {
    let caller = thread::current().id();
    assert_eq!(map(9, 1, |_| thread::current().id()), vec![caller; 9]);
}

#[test]
fn idle_worker_takes_from_busy_worker() {
    let (send, receive) = std::sync::mpsc::channel();
    let receive = Mutex::new(receive);
    // Worker zero starts with 0..4. Only a thief can run 3 while 0 waits.
    let (start, started) = std::sync::mpsc::channel();
    let started = Mutex::new(started);
    let limit = std::time::Duration::from_secs(5);
    let ids = map(8, 2, |i| {
        if i == 4 {
            started.lock().unwrap().recv_timeout(limit).unwrap();
        }
        if i == 0 {
            start.send(()).unwrap();
            receive.lock().unwrap().recv_timeout(limit).unwrap();
        } else if i == 3 {
            send.send(()).unwrap();
        }
        thread::current().id()
    });
    assert_ne!(ids[0], ids[3]);
}

#[test]
fn panic_reaches_caller() {
    assert!(std::panic::catch_unwind(|| map(20, 3, |i| assert_ne!(i, 7))).is_err());
}

#[test]
fn workers_stay_within_budget_for_many_small_tasks() {
    for limit in [1, 2, 5] {
        let ids = map(1024, limit, |_| thread::current().id());
        let threads: std::collections::HashSet<_> = ids.into_iter().collect();
        assert!(threads.len() <= limit);
    }
}
