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
    let used = AtomicUsize::new(0);
    let ids = super::scheduler::schedule(8, 2, &used, |i| {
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

#[test]
fn helper_panic_preserves_payload_and_releases_budget() {
    let caller = thread::current().id();
    let (send, recv) = std::sync::mpsc::channel();
    let recv = Mutex::new(recv);
    let used = AtomicUsize::new(0);
    let result = std::panic::catch_unwind(|| {
        super::scheduler::schedule(32, 2, &used, |i| {
            if thread::current().id() != caller {
                send.send(()).unwrap();
                std::panic::panic_any(137usize);
            }
            if i == 0 {
                recv.lock()
                    .unwrap()
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
            }
        });
    });
    assert_eq!(result.unwrap_err().downcast_ref::<usize>(), Some(&137));
    assert_eq!(used.load(Ordering::Relaxed), 0);
}

#[test]
fn nested_batches_use_saturated_budget_inline() {
    let used = AtomicUsize::new(1);
    let caller = thread::current().id();
    let ids = super::scheduler::schedule(17, 2, &used, |_| thread::current().id());
    assert_eq!(ids, vec![caller; 17]);
    assert_eq!(used.load(Ordering::Relaxed), 1);
    assert_eq!(map(3, 0, |i| i), vec![0, 1, 2]);
}
