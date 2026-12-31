//! Opt-in monotonic wall timings; no per-phase clocks, timing allocations, or additional probes disabled.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct PhaseStats {
    pub calls: usize,
    pub inclusive: Duration,
    pub exclusive: Duration,
}
#[derive(Debug, Clone)]
pub struct CacheEvent {
    pub phase: &'static str,
    pub module: String,
    pub outcome: &'static str,
    pub reason: &'static str,
}
#[derive(Debug, Clone, Default)]
pub struct ProcessStats {
    pub attempted: usize,
    pub launched: usize,
    pub completed: usize,
    pub failed: usize,
}
#[derive(Debug, Clone)]
pub struct TimingReport {
    pub wall: Duration,
    pub phases: BTreeMap<&'static str, PhaseStats>,
    pub cache: Vec<CacheEvent>,
    pub processes: BTreeMap<&'static str, ProcessStats>,
}
struct State {
    start: Instant,
    phases: BTreeMap<&'static str, PhaseStats>,
    cache: Vec<CacheEvent>,
    processes: BTreeMap<&'static str, ProcessStats>,
    stack: Vec<Duration>,
}
thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
pub struct Capture(std::marker::PhantomData<std::rc::Rc<()>>);
impl Capture {
    pub fn start(start: Instant) -> Self {
        let elapsed = start.elapsed();
        STATE.with(|slot| {
            assert!(slot.borrow().is_none(), "nested timing capture");
            *slot.borrow_mut() = Some(State {
                start,
                phases: BTreeMap::from([(
                    "cli-start",
                    PhaseStats {
                        calls: 1,
                        inclusive: elapsed,
                        exclusive: elapsed,
                    },
                )]),
                cache: Vec::new(),
                processes: BTreeMap::new(),
                stack: Vec::new(),
            });
        });
        Self(std::marker::PhantomData)
    }
    pub fn report(&self) -> TimingReport {
        snapshot().expect("active timing capture")
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        STATE.with(|slot| *slot.borrow_mut() = None);
    }
}
pub(crate) fn enabled() -> bool {
    STATE.with(|slot| slot.borrow().is_some())
}
pub(crate) struct Span {
    name: &'static str,
    start: Option<Instant>,
}
pub(crate) fn span(name: &'static str) -> Span {
    let start = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let state = slot.as_mut()?;
        state.stack.push(Duration::ZERO);
        Some(Instant::now())
    });
    Span { name, start }
}
impl Drop for Span {
    fn drop(&mut self) {
        let Some(start) = self.start else { return };
        let elapsed = start.elapsed();
        STATE.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(state) = slot.as_mut() else { return };
            let children = state.stack.pop().expect("timing span");
            let phase = state.phases.entry(self.name).or_default();
            phase.calls += 1;
            phase.inclusive += elapsed;
            phase.exclusive += elapsed.saturating_sub(children);
            if let Some(parent) = state.stack.last_mut() {
                *parent += elapsed;
            }
        });
    }
}
pub fn measure<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    let _span = span(name);
    f()
}
pub(crate) fn snapshot() -> Option<TimingReport> {
    STATE.with(|slot| {
        let slot = slot.borrow();
        let state = slot.as_ref()?;
        Some(TimingReport {
            wall: state.start.elapsed(),
            phases: state.phases.clone(),
            cache: state.cache.clone(),
            processes: state.processes.clone(),
        })
    })
}
pub(crate) fn cache_event(
    phase: &'static str,
    module: &str,
    outcome: &'static str,
    reason: &'static str,
) {
    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.cache.push(CacheEvent {
                phase,
                module: module.to_owned(),
                outcome,
                reason,
            });
        }
    });
}
/// Only opt-in: old artifact name is evidence of a differently keyed artifact, not proof which hash component changed.
pub(crate) fn miss(
    phase: &'static str,
    module: &str,
    expected: &Path,
    prefix: &str,
    suffix: &str,
    missing_reason: &'static str,
) {
    if !enabled() {
        return;
    }
    let previous = missing_reason != "matching-key-metadata-missing"
        && measure("timing-observation", || {
            expected
                .parent()
                .and_then(|p| std::fs::read_dir(p).ok())
                .is_some_and(|entries| {
                    entries.flatten().any(|entry| {
                        entry.path() != expected
                            && entry
                                .file_name()
                                .to_str()
                                .and_then(|n| n.strip_prefix(prefix))
                                .and_then(|n| n.strip_suffix(suffix))
                                .is_some_and(|key| {
                                    key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())
                                })
                    })
                })
        });
    cache_event(
        phase,
        module,
        if previous { "invalidated" } else { "miss" },
        if previous {
            "different-key-artifact-observed"
        } else {
            missing_reason
        },
    );
}
fn process_event(name: &'static str, event: impl FnOnce(&mut ProcessStats)) {
    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            event(state.processes.entry(name).or_default());
        }
    });
}
/// All measured rustc commands have default stdio. Keep output() unchanged disabled.
pub(crate) fn rustc_output(cmd: &mut Command, linking: bool) -> io::Result<Output> {
    if !enabled() {
        return cmd.output();
    }
    let _span = span("rustc-subprocess");
    let kind = if linking {
        "rustc-with-link"
    } else {
        "rustc-no-executable-link"
    };
    counted_output(
        cmd,
        kind,
        "rustc-launch",
        if linking {
            "rustc-compile-link-wait"
        } else {
            "rustc-compile-wait"
        },
    )
}

/// Version detection is not a compilation; retain its existing output/error behavior.
pub(crate) fn rustc_version_output(cmd: &mut Command) -> io::Result<Output> {
    if !enabled() {
        return cmd.output();
    }
    counted_output(
        cmd,
        "rustc-version",
        "rustc-version-launch",
        "rustc-version-wait",
    )
}

/// Target discovery probes are neither compilation nor version-only checks.
pub fn rustc_target_probe(cmd: &mut Command) -> io::Result<Output> {
    if !enabled() {
        return cmd.output();
    }
    counted_output(
        cmd,
        "rustc-target-probe",
        "rustc-target-probe-launch",
        "rustc-target-probe-wait",
    )
}

fn counted_output(
    cmd: &mut Command,
    kind: &'static str,
    launch: &'static str,
    wait: &'static str,
) -> io::Result<Output> {
    process_event(kind, |p| p.attempted += 1);
    let child = match measure(launch, || {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }) {
        Ok(child) => {
            process_event(kind, |p| p.launched += 1);
            child
        }
        Err(err) => {
            process_event(kind, |p| p.failed += 1);
            return Err(err);
        }
    };
    let result = measure(wait, || child.wait_with_output());
    process_event(kind, |p| {
        if result.is_ok() {
            p.completed += 1;
        }
        if !result.as_ref().is_ok_and(|o| o.status.success()) {
            p.failed += 1;
        }
    });
    result
}
impl TimingReport {
    pub fn render(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        writeln!(out, "Timings (ms, wall): {:.3}", ms(self.wall)).unwrap();
        writeln!(out, "Phase | calls | inclusive_ms | exclusive_ms").unwrap();
        for (name, p) in &self.phases {
            writeln!(
                out,
                "timing {name} {} {:.3} {:.3}",
                p.calls,
                ms(p.inclusive),
                ms(p.exclusive)
            )
            .unwrap();
        }
        let exclusive: Duration = self.phases.values().map(|p| p.exclusive).sum();
        writeln!(
            out,
            "timing uninstrumented-wall {:.3}",
            ms(self.wall.saturating_sub(exclusive))
        )
        .unwrap();
        if self.processes.contains_key("rustc-with-link") {
            writeln!(out,"timing linking: not separately observable (included in rustc-compile-link-wait); subprocess CPU and launch overlap not measured").unwrap();
        } else {
            writeln!(
                out,
                "timing linking: no executable-linking rustc invocation observed"
            )
            .unwrap();
        }
        for (name, p) in &self.processes {
            writeln!(
                out,
                "process {name} attempted={} launched={} completed={} failed={}",
                p.attempted, p.launched, p.completed, p.failed
            )
            .unwrap();
        }
        let mut counts = BTreeMap::<_, (usize, usize, usize)>::new();
        for event in &self.cache {
            let row = counts.entry(event.phase).or_default();
            match event.outcome {
                "hit" => row.0 += 1,
                "invalidated" => {
                    row.1 += 1;
                    row.2 += 1;
                }
                _ => row.1 += 1,
            }
            writeln!(
                out,
                "cache {} {:?} {} {}",
                event.phase, event.module, event.outcome, event.reason
            )
            .unwrap();
        }
        for (phase, (hit, miss, invalidated)) in counts {
            writeln!(
                out,
                "cache-total {phase} hits={hit} misses={miss} invalidated={invalidated}"
            )
            .unwrap();
        }
        out
    }
}
pub(crate) mod fs {
    use super::measure;
    pub use std::fs::File;
    use std::{
        io,
        path::{Path, PathBuf},
    };
    macro_rules! path_call {
        ($name:ident -> $result:ty) => {
            pub fn $name(path: impl AsRef<Path>) -> io::Result<$result> {
                measure("filesystem", || std::fs::$name(path))
            }
        };
    }
    path_call!(read -> Vec<u8>);
    path_call!(read_to_string -> String);
    path_call!(read_dir -> std::fs::ReadDir);
    path_call!(create_dir -> ());
    path_call!(create_dir_all -> ());
    path_call!(remove_file -> ());
    path_call!(remove_dir_all -> ());
    path_call!(canonicalize -> PathBuf);
    path_call!(symlink_metadata -> std::fs::Metadata);
    path_call!(metadata -> std::fs::Metadata);
    pub fn create_new(path: impl AsRef<Path>) -> io::Result<File> {
        measure("filesystem", || File::create_new(path))
    }
    pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
        measure("filesystem", || std::fs::write(path, data))
    }
    pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
        measure("filesystem", || std::fs::rename(from, to))
    }
}
