use crate::cli_project::Project;
use std::fs;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_preview_apply_and_repeat() {
    let p = Project::new("lint-preview");
    p.write("local.phos", "def answer() -> Int:\n    return 17\n");
    p.write("nested/item.phos", "def value() -> Int:\n    return 23\n");
    let before = "# local nested:item\r\nimport local as alias # local\r\nfrom nested:item import value # nested:item\r\n\r\ndef main():\r\n    print(alias:answer(), value())\r\n";
    let after = before
        .replace("import local as", "import .local as")
        .replace("from nested:item import", "from .nested:item import");
    p.write("main.phos", before);
    let preview = p.invoke("lint", &["main.phos"]);
    assert!(preview.status.success(), "{preview:?}");
    let expected = "2:8-13: local -> .local\n3:6-17: nested:item -> .nested:item\n";
    assert_eq!(String::from_utf8_lossy(&preview.stdout), expected);
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), before);
    assert!(!p.0.join("cache").exists());
    let dry = p.invoke("lint", &["--fix", "--dry-run", "main.phos"]);
    assert!(dry.status.success(), "{dry:?}");
    assert_eq!(dry.stdout, preview.stdout);
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), before);
    let applied = p.invoke("lint", &["--fix", "main.phos"]);
    assert!(applied.status.success(), "{applied:?}");
    assert_eq!(applied.stdout, preview.stdout);
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), after);
    let again = p.invoke("lint", &["--fix", "main.phos"]);
    assert!(
        again.status.success() && again.stdout.is_empty(),
        "{again:?}"
    );
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), after);
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "17 23\n");
    }
}

#[test]
fn lint_ambiguous_and_stdlib_unchanged() {
    let p = Project::new("lint-ambiguous");
    for path in [
        "dupe.phos",
        "dupe/__init__.phos",
        "math.phos",
        "outer.phos",
        "outer/__init__.phos",
    ] {
        p.write(path, "def item() -> Int:\n    return 1\n");
    }
    let before =
        "import dupe outer missing\nimport core\nimport .math\n\ndef main():\n    print(1)\n";
    p.write("main.phos", before);
    let out = p.invoke("lint", &["--fix", "main.phos"]);
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), before);
}

#[test]
fn lint_symlink_and_hardlink_rejected() {
    #[cfg(unix)]
    {
        let p = Project::new("lint-links");
        let before = "import local\n\ndef main():\n    print(0)\n";
        p.write("main.phos", before);
        p.write("local.phos", "def item() -> Int:\n    return 1\n");
        std::os::unix::fs::symlink(p.0.join("main.phos"), p.0.join("alias.phos")).unwrap();
        std::os::unix::fs::symlink(&p.0, p.0.join("parent-link")).unwrap();
        for path in ["alias.phos", "parent-link/main.phos"] {
            let out = p.invoke("lint", &["--fix", path]);
            assert!(!out.status.success(), "{out:?}");
        }
        fs::hard_link(p.0.join("main.phos"), p.0.join("hard.phos")).unwrap();
        let out = p.invoke("lint", &["--fix", "main.phos"]);
        assert!(!out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), before);
        assert_eq!(fs::read_to_string(p.0.join("hard.phos")).unwrap(), before);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_root_relative_import_block_and_invalid_flags() {
    let p = Project::new("lint-block");
    p.write("local.phos", "def value() -> Int:\n    return 1\n");
    p.write("inner/near.phos", "def other() -> Int:\n    return 2\n");
    let before = "import:\n    meinproj:local as remote # root\n    near # sibling\n\ndef main():\n    print(remote:value(), near:other())\n";
    p.write("inner/main.phos", before);
    for args in [
        vec!["--dry-run", "inner/main.phos"],
        vec!["--fix", "--fix", "inner/main.phos"],
        vec!["--fix", "."],
        vec!["--fix", "inner/main.phos", "./inner/main.phos"],
    ] {
        let out = p.invoke("lint", &args);
        assert!(!out.status.success(), "{out:?}");
        assert_eq!(
            fs::read_to_string(p.0.join("inner/main.phos")).unwrap(),
            before
        );
    }
    let out = p.invoke("lint", &["--fix", "inner/main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "2:5-19: meinproj:local -> ..local\n3:5-9: near -> .near\n"
    );
    assert_eq!(
        fs::read_to_string(p.0.join("inner/main.phos")).unwrap(),
        before
            .replace("meinproj:local", "..local")
            .replace("    near #", "    .near #")
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_permissions_and_stdlib_override() {
    let p = Project::new("lint-permissions-override");
    p.write("util/local.phos", "def item() -> Int:\n    return 1\n");
    p.write("other.phos", "def item() -> Int:\n    return 2\n");
    p.write(
        "stdlib/util/local/__init__.phos",
        "def item() -> Int:\n    return 3\n",
    );
    let before = "import util:local other # Grüße\n\ndef main():\n    print(1)\n";
    p.write("main.phos", before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p.0.join("main.phos"), fs::Permissions::from_mode(0o640)).unwrap();
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&p.0)
        .env("PHOS_STDLIB", p.0.join("stdlib"))
        .args(["lint", "--fix", "main.phos"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "1:19-24: other -> .other\n"
    );
    assert_eq!(
        fs::read_to_string(p.0.join("main.phos")).unwrap(),
        before.replace(" other #", " .other #")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(p.0.join("main.phos"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn lint_extended_attributes_rejected_before_writes() {
    use std::{
        ffi::{c_char, c_int, c_void},
        os::fd::AsRawFd,
    };
    unsafe extern "C" {
        fn fsetxattr(
            fd: c_int,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            flags: c_int,
        ) -> c_int;
        fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, size: usize) -> isize;
    }
    let p = Project::new("lint-xattr");
    p.write("local.phos", "def item() -> Int:\n    return 1\n");
    let before = "import local\n\ndef main():\n    print(1)\n";
    p.write("main.phos", before);
    let f = fs::File::open(p.0.join("main.phos")).unwrap();
    let xattr = b"keep";
    let rc = unsafe {
        fsetxattr(
            f.as_raw_fd(),
            c"user.phos-lint-test".as_ptr(),
            xattr.as_ptr().cast(),
            xattr.len(),
            0,
        )
    };
    if rc != 0 {
        let error = std::io::Error::last_os_error();
        // Filesystem may not implement user xattrs; still ensure application
        // refuses if its metadata preflight cannot verify this filesystem.
        if error.raw_os_error() == Some(95) {
            eprintln!("xattr fixture unsupported: {error}");
            return;
        }
        panic!("setting test xattr: {error}");
    }
    let preview = p.invoke("lint", &["main.phos"]);
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(
        String::from_utf8_lossy(&preview.stdout),
        "1:8-13: local -> .local\n"
    );
    let dir_count = fs::read_dir(&p.0).unwrap().count();
    let out = p.invoke("lint", &["--fix", "main.phos"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("erweiterte Attribute"),
        "{out:?}"
    );
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), before);
    let f = fs::File::open(p.0.join("main.phos")).unwrap();
    let mut value = [0u8; 4];
    assert_eq!(
        unsafe {
            fgetxattr(
                f.as_raw_fd(),
                c"user.phos-lint-test".as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            )
        },
        4
    );
    assert_eq!(&value, xattr);
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), dir_count);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_project_prefix_and_relative_interpretations_are_ambiguous() {
    let p = Project::new("lint-project-prefix-ambiguity");
    p.write("phos.toml", "name = \"demo\"\n");
    p.write("helper.phos", "def answer() -> Int:\n    return 11\n");
    p.write("demo/helper.phos", "def answer() -> Int:\n    return 22\n");
    p.write(
        "inner/demo/helper.phos",
        "def answer() -> Int:\n    return 33\n",
    );
    for (file, root, value) in [
        ("main.phos", ".helper", "22\n"),
        ("inner/main.phos", "..helper", "33\n"),
    ] {
        // Both fixes are valid but choose different modules. Verify actual compiler parity.
        for (path, expected) in [(root, "11\n"), (".demo:helper", value)] {
            p.write(
                file,
                &format!("import {path}\n\ndef main():\n    print(helper:answer())\n"),
            );
            for profile in ["dev", "prod"] {
                let out = p.invoke("run", &[file, "-p", profile]);
                assert!(out.status.success(), "{out:?}");
                assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
            }
        }
        for before in [
            "import demo:helper # keep\n\ndef main():\n    print(helper:answer())\n",
            "from demo:helper import answer # keep\n\ndef main():\n    print(answer())\n",
        ] {
            p.write(file, before);
            let preview = p.invoke("lint", &[file]);
            let apply = p.invoke("lint", &["--fix", file]);
            assert!(
                preview.status.success() && preview.stdout.is_empty(),
                "{preview:?}"
            );
            assert!(
                apply.status.success() && apply.stdout.is_empty(),
                "{apply:?}"
            );
            assert_eq!(fs::read_to_string(p.0.join(file)).unwrap(), before);
        }
    }
    // Even an ambiguous relative interpretation, not just two unique files, blocks the hint.
    p.write(
        "demo/helper/__init__.phos",
        "def answer() -> Int:\n    return 44\n",
    );
    p.write(
        "main.phos",
        "import demo:helper\n\ndef main():\n    print(helper:answer())\n",
    );
    assert!(p.invoke("lint", &["main.phos"]).stdout.is_empty());
    // Remove the alternative, retain unique project prefix, including from-import in nested file.
    fs::remove_dir_all(p.0.join("demo")).unwrap();
    fs::remove_dir_all(p.0.join("inner/demo")).unwrap();
    for (file, path) in [("main.phos", ".helper"), ("inner/main.phos", "..helper")] {
        let before = "from demo:helper import answer # keep\n\ndef main():\n    print(answer())\n";
        p.write(file, before);
        let out = p.invoke("lint", &["--fix", file]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("1:6-17: demo:helper -> {path}\n")
        );
        assert_eq!(
            fs::read_to_string(p.0.join(file)).unwrap(),
            before.replace("demo:helper", path)
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn lint_macos_metadata_refused_without_replacement() {
    use std::{
        os::{macos::fs::MetadataExt as MacMetadataExt, unix::fs::MetadataExt},
        path::Path,
        process::Command,
    };
    fn system(tool: &str, args: &[&str]) -> String {
        let out = Command::new(tool).args(args).output().unwrap();
        assert!(out.status.success(), "{tool} {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    let p = Project::new("lint-macos-metadata");
    let root = p.0.canonicalize().unwrap();
    p.write("local.phos", "def item() -> Int:\n    return 17\n");
    let before = "# Grüße\r\nimport local # keep\r\n\r\ndef main():\r\n    print(local:item())\r\n";
    fn refused(p: &Project, root: &Path, file: &str, before: &str, why: &str) {
        let path = root.join(file);
        let meta = fs::metadata(&path).unwrap();
        let listing = system("/bin/ls", &["-lde@", path.to_str().unwrap()]);
        let dir = path.parent().unwrap();
        let entries = fs::read_dir(dir).unwrap().count();
        let preview = p.invoke("lint", &[file]);
        assert!(
            preview.status.success()
                && String::from_utf8_lossy(&preview.stdout).contains("local -> .local"),
            "{preview:?}"
        );
        let dry = p.invoke("lint", &["--fix", "--dry-run", file]);
        assert!(
            dry.status.success() && dry.stdout == preview.stdout,
            "{dry:?}"
        );
        let out = p.invoke("lint", &["--fix", file]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(why),
            "{out:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        let after = fs::metadata(&path).unwrap();
        assert_eq!(
            (
                after.ino(),
                after.uid(),
                after.gid(),
                after.mode(),
                after.st_flags()
            ),
            (
                meta.ino(),
                meta.uid(),
                meta.gid(),
                meta.mode(),
                meta.st_flags()
            )
        );
        assert_eq!(
            system("/bin/ls", &["-lde@", path.to_str().unwrap()]),
            listing
        );
        assert_eq!(fs::read_dir(dir).unwrap().count(), entries);
        assert!(!fs::read_dir(dir).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".phos-lint-")
        }));
    }
    p.write("tagged.phos", before);
    let tagged = root.join("tagged.phos");
    system(
        "/usr/bin/xattr",
        &[
            "-w",
            "user.phos-lint-test",
            "keep",
            tagged.to_str().unwrap(),
        ],
    );
    refused(&p, &root, "tagged.phos", before, "erweiterte Attribute");
    assert_eq!(
        system(
            "/usr/bin/xattr",
            &["-p", "user.phos-lint-test", tagged.to_str().unwrap()]
        )
        .trim_end(),
        "keep"
    );
    p.write("resource.phos", before);
    let resource = root.join("resource.phos");
    fs::write(resource.join("..namedfork/rsrc"), b"fixture resource fork").unwrap();
    refused(&p, &root, "resource.phos", before, "erweiterte Attribute");
    assert_eq!(
        fs::read(resource.join("..namedfork/rsrc")).unwrap(),
        b"fixture resource fork"
    );
    p.write("acl.phos", before);
    let acl = root.join("acl.phos");
    system(
        "/bin/chmod",
        &["+a", "everyone allow read", acl.to_str().unwrap()],
    );
    assert!(system("/bin/ls", &["-le", acl.to_str().unwrap()]).contains("everyone allow read"));
    refused(&p, &root, "acl.phos", before, "ACL");
    p.write("flagged.phos", before);
    let flagged = root.join("flagged.phos");
    system("/usr/bin/chflags", &["hidden", flagged.to_str().unwrap()]);
    assert_ne!(fs::metadata(&flagged).unwrap().st_flags(), 0);
    refused(&p, &root, "flagged.phos", before, "Dateiflags");
    // Introduce inherited ACL only after the clean source has been created.
    p.write("inherited/main.phos", before);
    p.write(
        "inherited/local.phos",
        "def item() -> Int:\n    return 17\n",
    );
    let inherited = root.join("inherited");
    system(
        "/bin/chmod",
        &[
            "+a",
            "everyone allow read,file_inherit",
            inherited.to_str().unwrap(),
        ],
    );
    let probe = inherited.join("probe");
    fs::write(&probe, "probe").unwrap();
    assert!(
        system("/bin/ls", &["-le", probe.to_str().unwrap()])
            .lines()
            .any(|s| s.contains("inherited") && s.contains("everyone"))
    );
    fs::remove_file(probe).unwrap();
    assert!(
        !system(
            "/bin/ls",
            &["-le", inherited.join("main.phos").to_str().unwrap()]
        )
        .contains("everyone allow")
    );
    refused(&p, &root, "inherited/main.phos", before, "ACL");
}

#[cfg(target_os = "macos")]
#[test]
fn lint_macos_automatic_provenance_preserved_or_concretely_refused() {
    use std::{
        os::{
            macos::fs::MetadataExt as MacMetadataExt,
            unix::fs::{MetadataExt, PermissionsExt},
        },
        path::Path,
        process::Command,
    };
    // Read the native value without assigning meaning or writing it.
    fn attributes(path: &Path) -> (String, Option<Vec<u8>>) {
        let names = Command::new("/usr/bin/xattr").arg(path).output().unwrap();
        assert!(names.status.success(), "{names:?}");
        let names = String::from_utf8(names.stdout).unwrap();
        let value = if names.lines().any(|name| name == "com.apple.provenance") {
            let out = Command::new("/usr/bin/xattr")
                .args(["-p", "-x", "com.apple.provenance"])
                .arg(path)
                .output()
                .unwrap();
            out.status.success().then_some(out.stdout)
        } else {
            None
        };
        (names, value)
    }
    let p = Project::new("lint-macos-auto-provenance");
    p.write("helper.phos", "def value() -> Int:\n    return 17\n");
    let before = "# Ä\r\nimport helper\r\ndef main():\r\n    print(helper:value())\r\n";
    let after = before.replace("import helper", "import .helper");
    p.write("main.phos", before);
    let path = p.0.join("main.phos");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let meta = fs::metadata(&path).unwrap();
    let attrs = attributes(&path);
    let preview = p.invoke("lint", &["--fix", "--dry-run", "main.phos"]);
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(
        String::from_utf8_lossy(&preview.stdout),
        "2:8-14: helper -> .helper\n"
    );
    assert_eq!(attributes(&path), attrs);
    let applied = p.invoke("lint", &["--fix", "main.phos"]);
    let after_meta = fs::metadata(&path).unwrap();
    assert_eq!(attributes(&path), attrs);
    assert_eq!(
        (
            after_meta.uid(),
            after_meta.gid(),
            after_meta.mode(),
            after_meta.st_flags()
        ),
        (meta.uid(), meta.gid(), meta.mode(), meta.st_flags())
    );
    if applied.status.success() {
        assert_eq!(applied.stdout, preview.stdout);
        assert_eq!(fs::read_to_string(&path).unwrap(), after);
        if attrs.0.lines().any(|name| name == "com.apple.provenance") {
            assert!(
                attrs.1.is_some(),
                "unreadable provenance cannot authorize replacement"
            );
        }
        let repeat = p.invoke("lint", &["--fix", "main.phos"]);
        assert!(
            repeat.status.success() && repeat.stdout.is_empty(),
            "{repeat:?}"
        );
    } else {
        let reason = String::from_utf8_lossy(&applied.stderr);
        assert!(reason.contains("com.apple.provenance"), "{applied:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(after_meta.ino(), meta.ino());
        // A later process may obtain different automatic staging metadata.
        // If it can now prove equality, the same invariant and idempotence
        // must hold; otherwise the original inode and bytes remain.
        let repeat = p.invoke("lint", &["--fix", "main.phos"]);
        if repeat.status.success() {
            assert_eq!(repeat.stdout, preview.stdout);
            assert_eq!(fs::read_to_string(&path).unwrap(), after);
            if attrs.0.lines().any(|name| name == "com.apple.provenance") {
                assert!(attrs.1.is_some());
            }
            let again = p.invoke("lint", &["--fix", "main.phos"]);
            assert!(
                again.status.success() && again.stdout.is_empty(),
                "{again:?}"
            );
        } else {
            assert!(String::from_utf8_lossy(&repeat.stderr).contains("com.apple.provenance"));
            assert_eq!(fs::metadata(&path).unwrap().ino(), meta.ino());
            assert_eq!(fs::read_to_string(&path).unwrap(), before);
        }
        eprintln!("native auto-provenance conservative refusal: {reason}");
    }
    assert_eq!(attributes(&path), attrs);
    let final_meta = fs::metadata(&path).unwrap();
    assert_eq!(
        (
            final_meta.uid(),
            final_meta.gid(),
            final_meta.mode(),
            final_meta.st_flags()
        ),
        (meta.uid(), meta.gid(), meta.mode(), meta.st_flags())
    );
    assert!(!fs::read_dir(&p.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".phos-lint-")
    }));
}

#[test]
fn lint_multiple_previews_order_and_no_write() {
    let p = Project::new("lint-many-preview");
    p.write("local.phos", "def answer() -> Int:\n    return 17\n");
    let before = "import local\n\ndef main():\n    print(1)\n";
    p.write("a.phos", before);
    p.write("z.phos", before);
    p.write("unchanged.phos", "def main():\n    print(1)\n");
    for args in [
        vec!["z.phos", "unchanged.phos", "a.phos"],
        vec!["--fix", "z.phos", "--dry-run", "unchanged.phos", "a.phos"],
    ] {
        let out = p.invoke("lint", &args);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "z.phos:1:8-13: local -> .local\na.phos:1:8-13: local -> .local\n"
        );
        for name in ["a.phos", "z.phos"] {
            assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), before);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_multiple_ordered_fix_and_preflight_failure() {
    let p = Project::new("lint-many-apply");
    p.write("local.phos", "def answer() -> Int:\n    return 17\n");
    let before = "import local\n\ndef main():\n    print(1)\n";
    p.write("a.phos", before);
    p.write("z.phos", before);
    fs::write(p.0.join("invalid.phos"), [0xff]).unwrap();
    for args in [
        vec!["--fix", "a.phos", "z.phos", "missing.phos"],
        vec!["--fix", "a.phos", "z.phos", "invalid.phos"],
        vec!["--fix", "a.phos", "z.phos", "./a.phos"],
        vec!["--fix", "a.phos", "z.phos", "."],
    ] {
        let out = p.invoke("lint", &args);
        assert!(!out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        for name in ["a.phos", "z.phos"] {
            assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), before);
        }
    }
    let out = p.invoke("lint", &["--fix", "z.phos", "a.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "z.phos:1:8-13: local -> .local\na.phos:1:8-13: local -> .local\n"
    );
    let after = before.replace("import local", "import .local");
    for name in ["a.phos", "z.phos"] {
        assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), after);
    }
    let again = p.invoke("lint", &["--fix", "z.phos", "a.phos"]);
    assert!(
        again.status.success() && again.stdout.is_empty(),
        "{again:?}"
    );
}

#[cfg(unix)]
#[test]
fn lint_multiple_link_failure_keeps_earlier_target() {
    let p = Project::new("lint-many-link");
    p.write("local.phos", "def answer() -> Int:\n    return 17\n");
    let before = "import local\n\ndef main():\n    print(1)\n";
    p.write("a.phos", before);
    p.write("z.phos", before);
    std::os::unix::fs::symlink(p.0.join("z.phos"), p.0.join("link.phos")).unwrap();
    fs::hard_link(p.0.join("z.phos"), p.0.join("hard.phos")).unwrap();
    for alias in ["link.phos", "hard.phos", "z.phos"] {
        let out = p.invoke("lint", &["--fix", "a.phos", alias]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert_eq!(fs::read_to_string(p.0.join("a.phos")).unwrap(), before);
        assert_eq!(fs::read_to_string(p.0.join("z.phos")).unwrap(), before);
    }
}
