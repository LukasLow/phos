#[cfg(unix)]
#[test]
fn executable_linker_diagnostics_dev_and_prod() {
    use crate::cli_project::Project;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let real_rustc = std::path::absolute(
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("rustc"))
            .find(|path| path.is_file())
            .unwrap(),
    )
    .unwrap();
    let p = Project::new("native-linker-diagnostics");
    p.write("main.phos", "def main():\n    print(7)\n");
    fs::create_dir(p.0.join("lib")).unwrap();
    p.write(
        "fixture.jsonl",
        r#"{"$message_type":"diagnostic","level":"warning","message":"unused variable","spans":[{}],"children":[]}
{"$message_type":"diagnostic","level":"error","message":"linking with `cc` failed: exit status: 1","spans":[],"children":[{"level":"note","message":"ld.lld: error: input.o: Unknown attribute kind (86) (Producer: 'LLVM20.1.8-rust' Reader: 'LLVM 19.1.7')","spans":[],"children":[]}]}
{"$message_type":"diagnostic","level":"error","message":"aborting due to 1 previous error; 1 warning emitted","spans":[],"children":[]}
"#,
    );
    // Synthetic stderr only for executable rustc invocations. Probes, runtime
    // libraries and metadata checks continue to use the real local compiler.
    p.write(
        "bin/rustc",
        r#"#!/bin/sh
json=0
library=0
for arg in "$@"; do
    case "$arg" in
        --error-format=json) json=1 ;;
        --crate-type=*|--emit=metadata) library=1 ;;
    esac
done
if [ "$json" = 1 ] && [ "$library" = 0 ] && [ "$PHOS_TEST_FAIL" = 1 ]; then
    cat "$PHOS_TEST_FIXTURE" >&2
    exit 1
fi
exec "$PHOS_TEST_RUSTC" "$@"
"#,
    );
    fs::set_permissions(p.0.join("bin/rustc"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(p.0.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();

    for profile in ["dev", "prod"] {
        let invoke = |command: &str, fail: bool| {
            Command::new(env!("CARGO_BIN_EXE_phos"))
                .current_dir(&p.0)
                .env("PHOS_HOME", p.0.join(format!("home-{profile}")))
                .env("PHOS_STDLIB", p.0.join("lib"))
                .env("PATH", &path)
                .env("PHOS_TEST_RUSTC", &real_rustc)
                .env("PHOS_TEST_FIXTURE", p.0.join("fixture.jsonl"))
                .env("PHOS_TEST_FAIL", if fail { "1" } else { "0" })
                .args([command, "main.phos", "-p", profile])
                .output()
                .unwrap()
        };
        let failure = invoke("build", true);
        let stderr = String::from_utf8_lossy(&failure.stderr);
        assert!(!failure.status.success(), "{failure:?}");
        assert!(stderr.contains("Natives Linken fehlgeschlagen"), "{stderr}");
        assert!(stderr.contains("Unknown attribute kind (86)"), "{stderr}");
        assert!(stderr.contains("LLD meldet"), "{stderr}");
        assert!(!stderr.contains("main.phos:1"), "{stderr}");
        let success = invoke("run", false);
        assert!(success.status.success(), "{success:?}");
        assert_eq!(success.stdout, b"7\n");
    }
}
