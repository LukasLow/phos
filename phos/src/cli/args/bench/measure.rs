//! Application benchmark: compile outside this module, then measure fresh
//! child processes and validate every observable result against a reference.
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_SAMPLES: usize = 10;
pub(crate) const DEFAULT_WARMUP_MS: u64 = 250;
pub(crate) const MAX_SAMPLES: usize = 1000;
pub(crate) const MAX_WARMUP_MS: u64 = 60_000;
pub(crate) const MAX_WARMUP_RUNS: usize = 10_000;
pub(crate) const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    pub samples: usize,
    pub warmup_ms: u64,
}

impl Options {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !(1..=MAX_SAMPLES).contains(&self.samples) {
            return Err(format!("--samples erwartet 1..={MAX_SAMPLES}"));
        }
        if self.warmup_ms > MAX_WARMUP_MS {
            return Err(format!("--warmup-ms erwartet 0..={MAX_WARMUP_MS}"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Reference,
    Warmup(usize),
    Sample(usize),
}

impl std::fmt::Display for Phase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reference => f.write_str("Referenzlauf"),
            Self::Warmup(n) => write!(f, "Aufwärmlauf {n}"),
            Self::Sample(n) => write!(f, "Messlauf {n}"),
        }
    }
}

struct Observation {
    elapsed: Duration,
    status: Result<(), String>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

pub(crate) struct Report {
    pub(crate) samples_ns: Vec<u128>,
    pub(crate) warmup_runs: usize,
    pub(crate) warmup_ns: u128,
    pub(crate) stdout_bytes: usize,
    pub(crate) stderr_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct Stats {
    pub(crate) median_ns: f64,
    pub(crate) min_ns: u128,
    pub(crate) max_ns: u128,
    pub(crate) stddev_ns: f64,
}

impl Report {
    pub(crate) fn stats(&self) -> Stats {
        // Validated sample count > 0; keep original order in the raw samples.
        let mut sorted = self.samples_ns.clone();
        sorted.sort_unstable();
        let n = sorted.len();
        let middle = n / 2;
        let median = if (n & 1) == 0 {
            sorted[middle - 1] as f64 / 2.0 + sorted[middle] as f64 / 2.0
        } else {
            sorted[middle] as f64
        };
        // Welford population variance, stable for nearby large samples.
        let mut mean = 0.0;
        let mut m2 = 0.0;
        for (i, &ns) in self.samples_ns.iter().enumerate() {
            let value = ns as f64;
            let delta = value - mean;
            mean += delta / (i + 1) as f64;
            m2 += delta * (value - mean);
        }
        Stats {
            median_ns: median,
            min_ns: sorted[0],
            max_ns: sorted[n - 1],
            stddev_ns: (m2 / n as f64).max(0.0).sqrt(),
        }
    }
}

fn collect(
    options: Options,
    mut observe: impl FnMut(Phase) -> Result<Observation, String>,
) -> Result<Report, String> {
    options.validate()?;
    let mut execute = |phase: Phase| -> Result<Observation, String> {
        let o = observe(phase).map_err(|e| format!("{phase}: {e}"))?;
        if let Err(ref status) = o.status {
            return Err(format!("{phase}: Programm beendet mit {status}"));
        }
        if o.stdout.len() > MAX_OUTPUT_BYTES || o.stderr.len() > MAX_OUTPUT_BYTES {
            return Err(format!(
                "{phase}: Ausgabe zu groß (maximal {MAX_OUTPUT_BYTES} Bytes pro Strom)"
            ));
        }
        Ok(o)
    };
    let reference = execute(Phase::Reference)?;
    let verify = |phase: Phase, out: &Observation| -> Result<(), String> {
        if out.stdout != reference.stdout {
            return Err(format!("{phase}: stdout weicht vom Referenzlauf ab"));
        }
        if out.stderr != reference.stderr {
            return Err(format!("{phase}: stderr weicht vom Referenzlauf ab"));
        }
        Ok(())
    };
    // Cumulative child-run time only; reference and verification are excluded.
    let mut warmup = Duration::ZERO;
    let mut warmup_runs = 0;
    while warmup < Duration::from_millis(options.warmup_ms) {
        if warmup_runs == MAX_WARMUP_RUNS {
            return Err(format!(
                "Aufwärmziel nach {MAX_WARMUP_RUNS} Läufen nicht erreicht; --warmup-ms reduzieren"
            ));
        }
        warmup_runs += 1;
        let phase = Phase::Warmup(warmup_runs);
        let out = execute(phase)?;
        verify(phase, &out)?;
        warmup = warmup.saturating_add(out.elapsed);
    }
    let mut samples_ns = Vec::with_capacity(options.samples);
    for n in 1..=options.samples {
        let phase = Phase::Sample(n);
        let out = execute(phase)?;
        verify(phase, &out)?;
        samples_ns.push(out.elapsed.as_nanos());
    }
    Ok(Report {
        samples_ns,
        warmup_runs,
        warmup_ns: warmup.as_nanos(),
        stdout_bytes: reference.stdout.len(),
        stderr_bytes: reference.stderr.len(),
    })
}

fn read_output(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take((MAX_OUTPUT_BYTES + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > MAX_OUTPUT_BYTES {
        return Err(io::Error::other(format!(
            "Ausgabe zu groß (maximal {MAX_OUTPUT_BYTES} Bytes pro Strom)"
        )));
    }
    Ok(data)
}

fn observe_process(path: &Path, args: &[String]) -> Result<Observation, String> {
    let start = Instant::now();
    let mut child = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Konnte Programm nicht starten: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    // Drain both streams concurrently so large writes cannot deadlock the
    // normal app. Each reader retains at most MAX_OUTPUT_BYTES + 1 bytes.
    // The app itself must terminate; no per-child timeout in this command.
    let (status, stdout, stderr) = std::thread::scope(|scope| {
        let stdout = match std::thread::Builder::new().spawn_scoped(scope, || read_output(stdout)) {
            Ok(t) => t,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let stderr = match std::thread::Builder::new().spawn_scoped(scope, || read_output(stderr)) {
            Ok(t) => t,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout.join();
                return Err(e);
            }
        };
        let status = child.wait();
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let stdout = stdout
            .join()
            .map_err(|_| io::Error::other("stdout-Leser abgebrochen"))??;
        let stderr = stderr
            .join()
            .map_err(|_| io::Error::other("stderr-Leser abgebrochen"))??;
        Ok::<_, io::Error>((status?, stdout, stderr))
    })
    .map_err(|e| format!("Konnte Programmausgabe nicht erfassen: {e}"))?;
    Ok(Observation {
        elapsed: start.elapsed(),
        status: if status.success() {
            Ok(())
        } else {
            Err(status.to_string())
        },
        stdout,
        stderr,
    })
}

pub(crate) fn measure(path: &Path, args: &[String], options: Options) -> Result<Report, String> {
    collect(options, |_| observe_process(path, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observation(ms: u64, stdout: &[u8], stderr: &[u8]) -> Observation {
        Observation {
            elapsed: Duration::from_millis(ms),
            status: Ok(()),
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
        }
    }

    #[test]
    fn exact_statistics_exclude_reference_and_warmup() {
        let mut times = [1000, 3, 3, 1, 7, 3, 5].into_iter();
        let mut phases = Vec::new();
        let r = collect(
            Options {
                samples: 4,
                warmup_ms: 5,
            },
            |phase| {
                phases.push(phase.to_string());
                Ok(observation(times.next().unwrap(), b"expected", b"err"))
            },
        )
        .unwrap();
        assert_eq!(
            phases,
            [
                "Referenzlauf",
                "Aufwärmlauf 1",
                "Aufwärmlauf 2",
                "Messlauf 1",
                "Messlauf 2",
                "Messlauf 3",
                "Messlauf 4"
            ]
        );
        assert_eq!(r.warmup_runs, 2);
        assert_eq!(r.warmup_ns, 6_000_000);
        assert_eq!(r.samples_ns, [1_000_000, 7_000_000, 3_000_000, 5_000_000]);
        let s = r.stats();
        assert_eq!(s.median_ns, 4_000_000.0);
        assert_eq!(s.min_ns, 1_000_000);
        assert_eq!(s.max_ns, 7_000_000);
        assert!((s.stddev_ns - 5.0_f64.sqrt() * 1_000_000.0).abs() < 0.001);
        assert_eq!((r.stdout_bytes, r.stderr_bytes), (8, 3));
    }

    #[test]
    fn zero_warmup_and_single_sample() {
        let mut calls = 0;
        let r = collect(
            Options {
                samples: 1,
                warmup_ms: 0,
            },
            |_| {
                calls += 1;
                Ok(observation(3, b"", b""))
            },
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(r.warmup_runs, 0);
        assert_eq!(r.stats().median_ns, 3_000_000.0);
        assert_eq!(r.stats().stddev_ns, 0.0);
    }

    #[test]
    fn invalid_options_and_nonadvancing_warmup_are_bounded() {
        for options in [
            Options {
                samples: 0,
                warmup_ms: 0,
            },
            Options {
                samples: MAX_SAMPLES + 1,
                warmup_ms: 0,
            },
            Options {
                samples: 1,
                warmup_ms: MAX_WARMUP_MS + 1,
            },
        ] {
            assert!(collect(options, |_| panic!("invalid options must not launch")).is_err());
        }
        let mut calls = 0;
        let err = collect(
            Options {
                samples: 1,
                warmup_ms: 1,
            },
            |_| {
                calls += 1;
                Ok(observation(0, b"", b""))
            },
        )
        .err()
        .unwrap();
        assert_eq!(calls, 1 + MAX_WARMUP_RUNS);
        assert!(err.contains("Aufwärmziel"));
    }

    #[test]
    fn mismatch_nonzero_and_capture_error_never_return_partial_stats() {
        for (phase_index, stream) in [(1, "stdout"), (2, "stderr"), (3, "exit"), (0, "exit")] {
            let mut calls = 0;
            let e = collect(
                Options {
                    samples: 2,
                    warmup_ms: 1,
                },
                |_| {
                    let mut o = observation(1, b"a", b"b");
                    if calls == phase_index {
                        match stream {
                            "stdout" => o.stdout = b"x".to_vec(),
                            "stderr" => o.stderr = b"y".to_vec(),
                            _ => o.status = Err("exit status 7".into()),
                        }
                    }
                    calls += 1;
                    Ok(o)
                },
            )
            .err()
            .unwrap();
            assert!(
                e.contains(stream) || (stream == "exit" && e.contains("exit status 7")),
                "{e}"
            );
            assert_eq!(calls, phase_index + 1);
        }
        assert!(
            collect(
                Options {
                    samples: 1,
                    warmup_ms: 0
                },
                |_| Err("Stromfehler".into())
            )
            .is_err()
        );
    }

    #[test]
    fn per_stream_output_limit() {
        assert_eq!(
            read_output(&vec![0; MAX_OUTPUT_BYTES][..]).unwrap().len(),
            MAX_OUTPUT_BYTES
        );
        assert!(read_output(&vec![1; MAX_OUTPUT_BYTES + 1][..]).is_err());
    }
}
