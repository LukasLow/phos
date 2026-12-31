use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use phos::comptime::BuildContext;
use phos::driver::Driver;

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn unique_cache(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    repo_root()
        .join("phos/target/test-work")
        .join(format!("test-{tag}-{nanos}"))
}

#[test]
fn dev_vs_prod_profile_selects_active_module_and_strips_dead_branches() {
    let cache = unique_cache("comptime-dev-prod");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let pkg = repo_root().join("examples/comptime_profile/main.phos");

    // 1. Dev build (profile = "dev"): loads ONLY routing_dev + main (2 modules total!)
    let (dev_out, dev_stats) = driver
        .run(&pkg, false)
        .expect("dev build of comptime_profile must succeed");
    assert!(
        dev_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dev_out.stderr)
    );
    let dev_stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(
        dev_stdout.contains("DEV-ROUTER -> /health (live-reload)"),
        "dev stdout: {dev_stdout}"
    );
    assert!(
        dev_stdout.contains("mode: development (debug routes enabled)"),
        "dev stdout: {dev_stdout}"
    );
    assert!(
        dev_stdout.contains("profile: dev"),
        "dev stdout: {dev_stdout}"
    );
    assert!(
        dev_stdout.contains(&format!(
            "target: {} {}",
            BuildContext::host_os(),
            BuildContext::host_arch()
        )),
        "dev stdout: {dev_stdout}"
    );
    assert_eq!(
        dev_stats.modules_total, 2,
        "only active routing_dev + main should be loaded, got {dev_stats:?}"
    );

    // Verify emitted Rust for dev does NOT contain inactive prod/staging branches or windows module!
    let dev_rs = driver.emit_rust(&pkg, false).expect("emit dev rust");
    assert!(dev_rs.contains("routing_dev"), "dev rs:\n{dev_rs}");
    assert!(
        !dev_rs.contains("routing_prod"),
        "dead prod module leaked:\n{dev_rs}"
    );
    assert!(
        !dev_rs.contains("socket_windows_only"),
        "dead windows module leaked:\n{dev_rs}"
    );
    assert!(
        !dev_rs.contains("mode: production"),
        "dead prod branch leaked into codegen:\n{dev_rs}"
    );
    assert!(
        !dev_rs.contains("mode: staging"),
        "dead staging branch leaked into codegen:\n{dev_rs}"
    );

    // 2. Prod build (profile = "prod"): loads ONLY routing_prod + main (2 modules total!)
    let (prod_out, prod_stats) = driver
        .run(&pkg, true)
        .expect("prod build of comptime_profile must succeed");
    assert!(
        prod_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&prod_out.stderr)
    );
    let prod_stdout = String::from_utf8_lossy(&prod_out.stdout);
    assert!(
        prod_stdout.contains("PROD-ROUTER -> /health (cached)"),
        "prod stdout: {prod_stdout}"
    );
    assert!(
        prod_stdout.contains("mode: production (optimized)"),
        "prod stdout: {prod_stdout}"
    );
    assert!(
        prod_stdout.contains("profile: prod"),
        "prod stdout: {prod_stdout}"
    );
    assert_eq!(
        prod_stats.modules_total, 2,
        "only active routing_prod + main should be loaded, got {prod_stats:?}"
    );

    let prod_rs = driver.emit_rust(&pkg, true).expect("emit prod rust");
    assert!(prod_rs.contains("routing_prod"), "prod rs:\n{prod_rs}");
    assert!(
        !prod_rs.contains("routing_dev"),
        "dead dev module leaked:\n{prod_rs}"
    );
    assert!(
        !prod_rs.contains("mode: development"),
        "dead dev branch leaked into prod bundle:\n{prod_rs}"
    );

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn inactive_os_branch_with_missing_module_does_not_affect_host_build() {
    let cache = unique_cache("comptime-inactive-os");
    let temp_pkg = cache.join("pkg");
    std::fs::create_dir_all(&temp_pkg).unwrap();
    std::fs::write(
        temp_pkg.join("phos.toml"),
        "[package]\nname = \"os_guard\"\nnamespace = \"test/os_guard\"\n",
    )
    .unwrap();
    std::fs::write(
        temp_pkg.join("main.phos"),
        r#"import build

comptime if build:OS == "windows":
    from .nonexistent_windows_socket import open_win_socket
    import completely_missing_win_api
else:
    comptime if build:OS == "wasm" and build:ARCH == "wasm32":
        from .nonexistent_wasm_bridge import js_call
    else:
        def platform_ok() -> Str:
            return "native:" + build:OS + ":" + build:ARCH

def main():
    comptime if build:OS == "windows":
        open_win_socket()
    else:
        comptime if not (build:OS == "windows" or build:OS == "wasm"):
            print(platform_ok())
        else:
            print("fallback")
"#,
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");

    // Host build on macOS/Linux ignores the missing Windows/WASM imports completely!
    let (out, stats) = driver
        .run(&temp_pkg.join("main.phos"), false)
        .expect("host build must succeed while ignoring inactive OS branch");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "native:{}:{}",
        BuildContext::host_os(),
        BuildContext::host_arch()
    );
    assert!(
        stdout.contains(&expected),
        "expected `{expected}` in:\n{stdout}"
    );
    assert_eq!(stats.modules_total, 1);

    // Conversely, if we explicitly check with a Windows BuildContext, it DOES try to load the Windows module!
    let win_ctx = BuildContext::dev().with_os("windows").with_arch("x86_64");
    let win_err = driver
        .check_with_context(&temp_pkg, &win_ctx)
        .expect_err("windows context must try to load windows module");
    let rendered = win_err.render();
    assert!(
        rendered.contains("completely_missing_win_api")
            || rendered.contains("nonexistent_windows_socket"),
        "expected missing windows module error, got:\n{rendered}"
    );

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn custom_profile_staging_works_via_driver_and_cli_and_isolates_cache() {
    let cache = unique_cache("comptime-staging");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let pkg = repo_root().join("examples/comptime_profile/main.phos");

    let staging_ctx = BuildContext::for_host("staging");
    let (out, stats) = driver
        .run_with_context(&pkg, &staging_ctx)
        .expect("staging build must succeed");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("mode: staging (pre-release)"),
        "staging stdout: {stdout}"
    );
    assert!(
        stdout.contains("PROD-ROUTER -> /health (cached)"),
        "staging stdout should use else branch router: {stdout}"
    );
    assert!(
        stdout.contains("profile: staging"),
        "staging stdout: {stdout}"
    );
    assert_eq!(stats.modules_total, 2);

    // Building dev right after staging must NOT collide in cache!
    let (dev_out, _) = driver.run(&pkg, false).expect("dev build after staging");
    let dev_stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(
        dev_stdout.contains("mode: development (debug routes enabled)"),
        "dev stdout after staging: {dev_stdout}"
    );

    // Re-running staging hits cache cleanly (0 modules compiled)!
    let (staging_out2, stats2) = driver
        .run_with_context(&pkg, &staging_ctx)
        .expect("warm staging build");
    assert_eq!(String::from_utf8_lossy(&staging_out2.stdout), stdout);
    assert_eq!(
        stats2.modules_compiled, 0,
        "expected warm cache hit: {stats2:?}"
    );

    // End-to-end CLI verification: `phos run <pkg> -p staging`
    let cli_bin = PathBuf::from(env!("CARGO_BIN_EXE_phos"));
    let cli_out = Command::new(&cli_bin)
        .arg("run")
        .arg(&pkg)
        .arg("-p")
        .arg("staging")
        .env("PHOS_HOME", &cache)
        .output()
        .expect("phos CLI must execute");
    assert!(
        cli_out.status.success(),
        "CLI stderr: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_stdout = String::from_utf8_lossy(&cli_out.stdout);
    assert!(
        cli_stdout.contains("mode: staging (pre-release)"),
        "CLI stdout: {cli_stdout}"
    );
    assert!(
        cli_stdout.contains("profile: staging"),
        "CLI stdout: {cli_stdout}"
    );

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn nested_top_level_and_function_comptime_if_with_custom_os_and_arch() {
    let cache = unique_cache("comptime-nested");
    let temp_pkg = cache.join("pkg");
    std::fs::create_dir_all(&temp_pkg).unwrap();
    std::fs::write(
        temp_pkg.join("phos.toml"),
        "[package]\nname = \"nested_ct\"\nnamespace = \"test/nested_ct\"\n",
    )
    .unwrap();
    std::fs::write(
        temp_pkg.join("main.phos"),
        r#"import build

comptime if build:PROFILE != "prod":
    comptime if build:ARCH == "arm64":
        type Tag all:
            label Str
    else:
        type Tag all:
            label Str

def main():
    tag := Tag(label=build:PROFILE + "/" + build:OS + "/" + build:ARCH)
    print(tag.label)
"#,
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let ctx = BuildContext {
        profile: "dev".to_string(),
        os: "linux".to_string(),
        arch: "riscv64".to_string(),
        lto: None,
        size_optimization: None,
    };
    let rs = driver
        .emit_rust_with_context(&temp_pkg, &ctx)
        .expect("emit with custom linux/riscv64 ctx");
    assert!(rs.contains("pub struct Tag"), "rs:\n{rs}");
    assert!(rs.contains("\"dev\""), "rs:\n{rs}");
    assert!(rs.contains("\"linux\""), "rs:\n{rs}");
    assert!(rs.contains("\"riscv64\""), "rs:\n{rs}");

    let _ = std::fs::remove_dir_all(&cache);
}
