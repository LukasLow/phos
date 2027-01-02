//! A separate executable entry and process per case keeps main and stdout isolated.
use super::*;
use crate::{
    api::Test,
    ast::{Expr, FnDecl, Program, Stmt},
    embedded_stdlib::Inspection,
    test_id::{TestDescriptor, TestNameFilter, TestObserver, TestScope, describe_tests},
};
use std::{
    io,
    process::{ExitStatus, Output, Stdio},
    time::Duration,
};

/// Offline view of the same graph preparation used by actual test execution.
/// It never probes rustc or creates a build cache.
pub struct TestDiscovery {
    driver: Driver,
    _inspection: Inspection,
}

impl TestDiscovery {
    pub fn open() -> Result<Self, CompileError> {
        let inspection = Inspection::open().map_err(|e| CompileError::Io(e.to_string()))?;
        Ok(Self {
            driver: Driver {
                cache_dir: resolve_cache_dir().map_err(|e| CompileError::Io(e.to_string()))?,
                rustc_version: String::new(),
                stdlib_dir: inspection.root.clone(),
                _stdlib_lease: None,
                external: None,
                default_prod_lto: None,
                file_target: false,
            },
            _inspection: inspection,
        })
    }

    pub fn stdlib_root(&self) -> &Path {
        self.driver.stdlib_root()
    }

    pub fn list_file(&self, path: &Path) -> Result<Vec<TestDescriptor>, CompileError> {
        self.list_file_with_context(path, &BuildContext::dev())
    }

    pub fn list_file_with_context(
        &self,
        path: &Path,
        ctx: &BuildContext,
    ) -> Result<Vec<TestDescriptor>, CompileError> {
        let prepared = self.driver.prepare_tests(path, true, ctx)?;
        Ok(prepared.descriptors)
    }
}

/// Resolved test graph and its stable descriptors. Execution consumes this
/// same graph, preventing a second discovery from changing checked identities.
pub struct PreparedTests {
    ctx: BuildContext,
    path: PathBuf,
    manifest: PackageManifest,
    modules: Vec<ParsedModule>,
    descriptors: Vec<TestDescriptor>,
}

impl PreparedTests {
    pub fn descriptors(&self) -> &[TestDescriptor] {
        &self.descriptors
    }
}

impl Driver {
    pub fn stdlib_root(&self) -> &Path {
        &self.stdlib_dir
    }

    fn prepare_tests(
        &self,
        path: &Path,
        offline: bool,
        ctx: &BuildContext,
    ) -> Result<PreparedTests, CompileError> {
        let target = resolve_entry_path(path)?;
        let (manifest, modules) =
            self.load_module_graph_with_policy(&target, ctx, true, offline, false)?;
        let entry = modules.last().unwrap();
        let stdlib_root = self
            .stdlib_dir
            .canonicalize()
            .map_err(|e| CompileError::Io(e.to_string()))?;
        let (scope, source) = if let Ok(relative) = target.strip_prefix(&stdlib_root) {
            (TestScope::Stdlib, relative)
        } else if manifest.manifest_path.is_file() {
            (
                TestScope::Project(manifest.name.clone()),
                target.strip_prefix(&manifest.root_dir).unwrap_or(&target),
            )
        } else {
            (TestScope::Standalone, target.as_path())
        };
        let descriptors = describe_tests(scope, source, &entry.program.tests);
        Ok(PreparedTests {
            ctx: ctx.clone(),
            path: path.to_owned(),
            manifest,
            modules,
            descriptors,
        })
    }

    /// Prepare actual execution using the ordinary package-resolution policy,
    /// unlike the strictly offline list-only inspection.
    pub fn prepare_test_file(&self, path: &Path) -> Result<PreparedTests, CompileError> {
        self.prepare_test_file_with_context(path, &BuildContext::dev())
    }

    pub fn prepare_test_file_with_context(
        &self,
        path: &Path,
        ctx: &BuildContext,
    ) -> Result<PreparedTests, CompileError> {
        self.prepare_tests(path, false, ctx)
    }

    pub fn test_file(&self, path: &Path) -> Result<(usize, usize), CompileError> {
        self.test_file_filtered(path, None)
    }

    pub fn test_file_filtered(
        &self,
        path: &Path,
        filter: Option<&TestNameFilter<'_>>,
    ) -> Result<(usize, usize), CompileError> {
        self.test_file_observed(path, filter, None)
    }

    /// Observe only completed child executions, including unsuccessful exits.
    /// Compiler and stdout-file preparation/cleanup timings remain separate.
    pub fn test_file_observed(
        &self,
        path: &Path,
        filter: Option<&TestNameFilter<'_>>,
        observer: Option<&mut TestObserver<'_>>,
    ) -> Result<(usize, usize), CompileError> {
        self.test_file_observed_with_timeout(path, filter, observer, None)
    }

    /// The optional limit applies to each test executable, not compilation.
    pub fn test_file_with_timeout(
        &self,
        path: &Path,
        filter: Option<&TestNameFilter<'_>>,
        timeout: Option<Duration>,
    ) -> Result<(usize, usize), CompileError> {
        self.test_file_observed_with_timeout(path, filter, None, timeout)
    }

    /// A killed and reaped timed-out child has a completed execution duration.
    pub fn test_file_observed_with_timeout(
        &self,
        path: &Path,
        filter: Option<&TestNameFilter<'_>>,
        observer: Option<&mut TestObserver<'_>>,
        timeout: Option<Duration>,
    ) -> Result<(usize, usize), CompileError> {
        self.execute_prepared_tests(self.prepare_test_file(path)?, filter, observer, timeout)
    }

    /// Execute exactly the graph prepared for identity preflight.
    pub fn execute_prepared_tests(
        &self,
        prepared: PreparedTests,
        filter: Option<&TestNameFilter<'_>>,
        mut observer: Option<&mut TestObserver<'_>>,
        timeout: Option<Duration>,
    ) -> Result<(usize, usize), CompileError> {
        let PreparedTests {
            ctx,
            path,
            mut manifest,
            mut modules,
            descriptors,
        } = prepared;
        let entry = modules.last_mut().unwrap();
        let tests = detach_test_cases(&mut entry.program);
        manifest.name = format!(
            "{}_tests_{}",
            manifest.name,
            hash_hex(&[entry.hl_display.as_bytes(), entry.hl_source.as_bytes()])
        );
        let mut total = 0;
        let mut failed = 0;
        for (test, descriptor) in tests.into_iter().zip(&descriptors) {
            if filter.is_some_and(|filter| !filter.matches(descriptor)) {
                continue;
            }
            total += 1;
            let mut graph = modules.clone();
            let module = graph.last_mut().unwrap();
            let test_line = test.span.line;
            module
                .program
                .items
                .push(Item::Fn(test_main(test, timeout.is_some())));
            module.fingerprint = compute_module_fingerprint(&module.program);
            // Assertion diagnostics contain source lines, unlike regular body hashes.
            module
                .fingerprint
                .module_body_hash
                .push_str(&format!("-{test_line}"));
            let built = if ctx.profile == "prod" {
                self.build_prod(manifest.clone(), graph, true, Instant::now(), &ctx)
            } else {
                self.build_dev(manifest.clone(), graph, true, Instant::now(), &ctx)
            };
            let result = built.and_then(|(bin, _)| {
                let observe = observer.is_some();
                execute(
                    bin.path(),
                    timeout,
                    |duration| {
                        if let Some(record) = observer.as_mut() {
                            record(descriptor, duration);
                        }
                    },
                    observe,
                )
                .map_err(|e| CompileError::Io(e.to_string()))
            });
            match result {
                Ok((out, false, errors)) if out.status.success() && errors.is_empty() => {
                    println!(
                        "ok {} ({}:{})",
                        descriptor.id.name,
                        path.display(),
                        descriptor.line
                    )
                }
                other => {
                    failed += 1;
                    eprintln!(
                        "FAILED {} ({}:{})",
                        descriptor.id.name,
                        path.display(),
                        descriptor.line
                    );
                    match other {
                        Ok((out, timed_out, errors)) => {
                            if timed_out {
                                eprintln!(
                                    "TIMEOUT {} ({} ms)",
                                    descriptor.id,
                                    timeout.unwrap().as_millis()
                                );
                            }
                            eprintln!(
                                "{}\n{}{}",
                                out.status,
                                String::from_utf8_lossy(&out.stdout),
                                String::from_utf8_lossy(&out.stderr)
                            );
                            for error in errors {
                                eprintln!("{error}");
                            }
                        }
                        Err(e) => eprint!("{}", e.render()),
                    }
                }
            }
        }
        Ok((total, failed))
    }
}

// Graph preparation has already resolved and expanded every test. Keep their
// bodies outside the graph cloned for each executable, and strip the original
// free-standing main once. Only the selected body becomes the synthetic main.
fn detach_test_cases(program: &mut Program) -> Vec<Test> {
    program
        .items
        .retain(|i| !matches!(i, Item::Fn(f) if f.receiver.is_none() && f.name == "main"));
    std::mem::take(&mut program.tests)
}

fn test_main(test: Test, timed: bool) -> FnDecl {
    let mut body = test.body;
    if timed {
        body.insert(
            0,
            Stmt::Expr {
                expr: Expr::Call {
                    callee: Box::new(Expr::Ident(
                        crate::codegen::TIMED_TEST_CLOCK_INTRINSIC.into(),
                        test.span,
                    )),
                    args: vec![],
                    span: test.span,
                },
                span: test.span,
            },
        );
    }
    FnDecl {
        receiver: None,
        name: "main".into(),
        name_span: test.span,
        foreign: None,
        generics: vec![],
        params: vec![],
        ret: None,
        body,
        span: test.span,
    }
}

fn execute(
    bin: &Path,
    timeout: Option<Duration>,
    record: impl FnOnce(Duration),
    observe: bool,
) -> io::Result<(Output, bool, Vec<String>)> {
    // The test can change its own cwd; executable and communication paths
    // must not depend on that cwd, even with an explicitly relative cache.
    let bin = std::path::absolute(bin)?;
    let path = bin.with_extension(format!("{}.stdout", std::process::id()));
    let file = fs::create_new(&path)?;
    let result = (|| {
        let mut errors = Vec::new();
        let (mut out, timed_out) = if let Some(limit) = timeout {
            // Files avoid blocked pipe writers during a bounded wait. The
            // original unbounded runner keeps its existing output path.
            let error_path = bin.with_extension(format!("{}.stderr", std::process::id()));
            let error_file = fs::create_new(&error_path)?;
            let clock_path = bin.with_extension(format!("{}.duration", std::process::id()));
            let clock_file = match fs::create_new(&clock_path) {
                Ok(file) => file,
                Err(error) => {
                    let _ = fs::remove_file(&error_path);
                    return Err(error);
                }
            };
            drop(clock_file);
            let result = (|| {
                let (status, killed) = crate::timings::measure("test-execution", || {
                    let child = Command::new(&bin)
                        .env("PHOS_TEST_STDOUT", &path)
                        .env("PHOS_TEST_DURATION", &clock_path)
                        .stdin(Stdio::null())
                        .stdout(file)
                        .stderr(error_file)
                        .spawn()?;
                    wait_bounded(child, limit)
                })?;
                let measured = fs::read_to_string(&clock_path)
                    .ok()
                    .and_then(|s| s.parse::<u128>().ok())
                    .and_then(|ns| {
                        let sec = u64::try_from(ns / 1_000_000_000).ok()?;
                        Some(Duration::new(sec, (ns % 1_000_000_000) as u32))
                    });
                let timed_out =
                    killed || measured.is_some_and(|elapsed| deadline_exceeded(elapsed, limit));
                if observe {
                    if let Some(elapsed) = measured {
                        record(elapsed);
                    } else if killed {
                        record(limit);
                    }
                }
                if !killed && measured.is_none() && status.success() {
                    errors.push("Testabschluss ohne gültigen Zeitmesswert".into());
                }
                let stderr = if timed_out || !status.success() || !errors.is_empty() {
                    read_output(&error_path, &mut errors)
                } else {
                    Vec::new()
                };
                Ok::<_, io::Error>((
                    Output {
                        status,
                        stdout: Vec::new(),
                        stderr,
                    },
                    timed_out,
                ))
            })();
            let _ = fs::remove_file(error_path);
            let _ = fs::remove_file(clock_path);
            result?
        } else {
            (
                crate::timings::measure("test-execution", || {
                    let start = observe.then(Instant::now);
                    let result = Command::new(&bin)
                        .env("PHOS_TEST_STDOUT", &path)
                        .stdout(file)
                        .output();
                    if result.is_ok()
                        && let Some(start) = start
                    {
                        record(start.elapsed());
                    }
                    result
                })?,
                false,
            )
        };
        if timed_out || !out.status.success() || !errors.is_empty() {
            out.stdout = read_output(&path, &mut errors);
        }
        Ok((out, timed_out, errors))
    })();
    let _ = fs::remove_file(path);
    result
}

/// Kill and reap the direct test process at the per-execution deadline.
/// Rust std has no portable process-tree termination primitive.
fn wait_bounded(mut child: std::process::Child, limit: Duration) -> io::Result<(ExitStatus, bool)> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((status, false)),
            Ok(None) => {}
            Err(error) => {
                if child.kill().is_ok() {
                    let _ = child.wait();
                }
                return Err(error);
            }
        }
        let remaining = limit.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            match child.kill() {
                Ok(()) => return child.wait().map(|status| (status, true)),
                // A race with normal exit need not be reported as timeout.
                Err(error) => {
                    return match child.try_wait()? {
                        Some(status) => Ok((status, false)),
                        None => Err(error),
                    };
                }
            }
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

fn read_output(path: &Path, errors: &mut Vec<String>) -> Vec<u8> {
    match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            errors.push(format!("Ausgabefehler ({}): {error}", path.display()));
            Vec::new()
        }
    }
}

fn deadline_exceeded(elapsed: Duration, limit: Duration) -> bool {
    elapsed > limit
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    #[test]
    fn timed_test_fingerprint_rejects_previous_clock_version() {
        let test = Test {
            name: "clock upgrade".into(),
            span: crate::span::Span::new(1, 1, 4),
            body: vec![],
        };
        let mut current = crate::ast::Program::default();
        let span = test.span;
        current.items.push(Item::Fn(test_main(test, true)));
        let mut old = current.clone();
        let Item::Fn(f) = &mut old.items[0] else {
            unreachable!()
        };
        let Stmt::Expr {
            expr: Expr::Call { callee, .. },
            ..
        } = &mut f.body[0]
        else {
            unreachable!()
        };
        **callee = Expr::Ident("#test_clock".into(), span);
        let current = compute_module_fingerprint(&current);
        let old = compute_module_fingerprint(&old);
        assert_eq!(current.module_head_hash, old.module_head_hash);
        assert_ne!(current.module_body_hash, old.module_body_hash);
    }
    #[test]
    fn detached_cases_keep_order_and_fingerprint_of_each_synthetic_main() {
        let source = r#"def main():
    print("original")

def helper():
    print("helper")

test "duplicate":
    assert true

test "duplicate":
    assert false
"#;
        let original =
            crate::parser::parse(crate::lexer::lex(source, "test.phos").unwrap(), "test.phos")
                .unwrap();
        let descriptors = describe_tests(
            TestScope::Standalone,
            Path::new("test.phos"),
            &original.tests,
        );
        let mut detached = original.clone();
        let tests = detach_test_cases(&mut detached);
        assert!(detached.tests.is_empty());
        assert_eq!(detached.items.len(), 1);
        assert!(matches!(&detached.items[0], Item::Fn(f) if f.name == "helper"));
        assert_eq!(
            describe_tests(TestScope::Standalone, Path::new("test.phos"), &tests),
            descriptors
        );
        for test in tests {
            let selected = original
                .tests
                .iter()
                .find(|other| other.span.line == test.span.line)
                .unwrap();
            let mut previously_cloned = original.clone();
            previously_cloned
                .items
                .retain(|i| !matches!(i, Item::Fn(f) if f.receiver.is_none() && f.name == "main"));
            previously_cloned
                .items
                .push(Item::Fn(test_main(selected.clone(), false)));
            let previous = compute_module_fingerprint(&previously_cloned);

            let mut case = detached.clone();
            let body_ptr = test.body.as_ptr();
            let entry = test_main(test, false);
            assert_eq!(entry.body.as_ptr(), body_ptr, "untimed body is moved");
            case.items.push(Item::Fn(entry));
            let actual = compute_module_fingerprint(&case);
            assert_eq!(actual.module_head_hash, previous.module_head_hash);
            assert_eq!(actual.module_body_hash, previous.module_body_hash);
        }
    }

    #[test]
    fn completion_boundary_independent_of_polling() {
        let limit = Duration::from_nanos(10);
        assert!(!deadline_exceeded(Duration::from_nanos(9), limit));
        assert!(!deadline_exceeded(limit, limit));
        assert!(deadline_exceeded(Duration::from_nanos(11), limit));
    }
}
