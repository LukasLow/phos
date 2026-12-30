use super::*;

pub(super) struct Cache(pub(super) PathBuf);
impl Cache {
    pub(super) fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("phos-gc-unit-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub(super) fn lock(&self) -> Session<'_> {
        Session::lock(&self.0, false).unwrap()
    }
    fn artifact(&self) -> PathBuf {
        let path = self.0.join("caches/hello/dev/bin/main-abcdef0123456789");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "hello").unwrap();
        path
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn durations() {
    assert_eq!(parse("30d").unwrap(), 30 * DAY);
    assert_eq!(parse("7d").unwrap(), 7 * DAY);
    assert_eq!(parse("0").unwrap(), 0);
    for value in [
        "",
        " 1d",
        "1d ",
        "+1d",
        "-1d",
        "1",
        "d",
        "0d",
        "1h",
        "18446744073709551615d",
    ] {
        assert!(parse(value).is_err(), "{value}");
    }
}

#[test]
fn warm_hit_and_throttle_survive_reopening() {
    let c = Cache::new("warm");
    let path = c.artifact();
    let mut s = c.lock();
    s.record(&path, false, 10).unwrap();
    let slot = s
        .index
        .join(Entry::capture(&c.0, &path, 10).unwrap().unwrap().key());
    let read = || Entry::read(&slot).unwrap().unwrap();
    s.record(&path, true, DAY + 9).unwrap();
    assert_eq!(read().used, 10);
    s.record(&path, true, DAY + 10).unwrap();
    let record = read();
    assert_eq!(
        (record.created, record.used, record.size),
        (10, DAY + 10, 5)
    );
    assert_eq!(s.collect(DAY, 2 * DAY + 9, false).unwrap(), 0);
    drop(s);
    let s = c.lock();
    assert_eq!(s.collect(DAY, 2 * DAY + 10, false).unwrap(), 0);
    assert_eq!(s.collect(0, 4 * DAY, true).unwrap(), 0);
    assert!(path.exists());
    assert_eq!(s.collect(DAY, 3 * DAY + 9, false).unwrap(), 1);
    assert!(!path.exists() && !slot.exists());
}

#[test]
fn only_owned_files_and_no_active_build() {
    let c = Cache::new("owned");
    let path = c.artifact();
    let mut s = c.lock();
    assert!(Session::lock(&c.0, true).is_err());
    let bin = c.0.join(".bin/hello");
    fs::create_dir(c.0.join(".bin")).unwrap();
    fs::write(&bin, "out").unwrap();
    let foreign = path.with_file_name("other-abcdef0123456789");
    fs::write(&foreign, "old").unwrap();
    s.record(&foreign, true, 1).unwrap();
    s.record(&bin, false, 1).unwrap();
    s.record(&path, false, 1).unwrap();
    fs::write(&path, "replacement").unwrap();
    s.record(&path, true, 2).unwrap();
    assert_eq!(s.collect(DAY, 2 * DAY, true).unwrap(), 0);
    assert!(foreign.exists() && path.exists() && bin.exists());
    let stale = s.index.join("unknown.entry");
    fs::write(&stale, "broken").unwrap();
    s.record(&path, false, 2 * DAY).unwrap();
    assert_eq!(s.collect(DAY, 3 * DAY, true).unwrap(), 1);
    assert!(stale.exists() && foreign.exists() && bin.exists());
}

#[cfg(unix)]
#[test]
fn never_follow_links_or_mark_failed_collection_successful() {
    use std::os::unix::fs::symlink;
    let c = Cache::new("links");
    let path = c.artifact();
    let mut s = c.lock();
    s.record(&path, false, 1).unwrap();
    let dir = path.parent().unwrap();
    let moved = c.0.join(".bin");
    fs::rename(dir, &moved).unwrap();
    symlink(&moved, dir).unwrap();
    let stamp = s.index.join("last-success");
    let target = moved.join(path.file_name().unwrap());
    symlink(&target, &stamp).unwrap();
    assert!(s.collect(DAY, 2 * DAY, true).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "hello");
    fs::remove_file(&stamp).unwrap();
    assert_eq!(s.collect(DAY, 2 * DAY, true).unwrap(), 0);
    assert!(target.exists());
    fs::remove_file(dir).unwrap();
    fs::create_dir(dir).unwrap();
    symlink(&target, &path).unwrap();
    assert!(Entry::capture(&c.0, &path, 2).unwrap().is_none());
    assert!(Session::lock(&moved, true).is_err());
}

#[test]
fn revision_switch_bypasses_daily_throttle_but_respects_zero_and_manual_age() {
    let c = Cache::new("revision");
    let path = c.artifact();
    let mut s = c.lock();
    s.record(&path, false, DAY).unwrap();
    let mut old = Entry::capture(&c.0, &path, DAY).unwrap().unwrap();
    let slot = s.index.join(old.key());
    assert_eq!(
        Entry::read(&slot).unwrap().unwrap().build.as_deref(),
        Some(crate::version::CACHE_ID)
    );
    old.build = Some("0.0.2-old-compiler".into());
    fs::write(&slot, old.encode()).unwrap();
    fs::write(s.index.join("last-build"), "0.0.2-old-compiler").unwrap();
    let current = path.with_file_name("new-abcdef0123456789");
    fs::write(&current, "fresh").unwrap();
    s.record(&current, false, DAY).unwrap();
    assert_eq!(s.collect(30 * DAY, DAY, true).unwrap(), 0);
    assert_eq!(s.collect(0, DAY + 1, false).unwrap(), 0);
    assert!(path.exists());
    assert_eq!(s.collect(30 * DAY, DAY + 2, false).unwrap(), 1);
    assert!(!slot.exists() && !path.exists() && current.exists());
    assert_eq!(s.sweep(Collection::All, DAY + 3).unwrap(), 1);
    assert!(!current.exists());
}

#[test]
fn wipe_preserves_replacements_and_unowned_cache_contents() {
    let c = Cache::new("wipe-safety");
    let path = c.artifact();
    let mut s = c.lock();
    s.record(&path, false, DAY).unwrap();
    fs::write(&path, "replaced").unwrap();
    for dir in [
        ".bin",
        "packages",
        "caches/demo/dev/main/fns",
        "caches/demo/dev/main/c",
    ] {
        fs::create_dir_all(c.0.join(dir)).unwrap();
        fs::write(
            c.0.join(dir).join("main.head.abcdef0123456789.pfand"),
            "user",
        )
        .unwrap();
    }
    let marker =
        c.0.join("caches/demo/dev/main/fns/main.body.abcdef0123456789.pfand");
    s.write_auxiliary(&marker, b"abcdef0123456789").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&c.0, c.0.join("caches/linked")).unwrap();
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 1);
    assert!(!marker.exists());
    assert_eq!(fs::read_to_string(path).unwrap(), "replaced");
    for dir in [
        ".bin",
        "packages",
        "caches/demo/dev/main/fns",
        "caches/demo/dev/main/c",
    ] {
        assert_eq!(
            fs::read_to_string(c.0.join(dir).join("main.head.abcdef0123456789.pfand")).unwrap(),
            "user"
        );
    }
}

#[test]
fn wipe_keeps_copies_outside_the_package_and_module_layout() {
    let c = Cache::new("wipe-backup");
    let mut s = c.lock();
    for dir in [
        "demo.backup/dev/main",
        "demo/dev/main.backup",
        "demo/dev/main-backup",
        "demo/dev/123_start",
        "demo/profile-ABCDEF0123456789/main",
        "demo/prod/main",
    ] {
        let marker =
            c.0.join("caches")
                .join(dir)
                .join("fns/main.body.abcdef0123456789.pfand");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        s.write_auxiliary(&marker, b"abcdef0123456789").unwrap();
        s.sweep(Collection::All, DAY).unwrap();
        assert_eq!(
            marker.exists(),
            dir.contains("backup") || dir.contains("ABCDEF")
        );
    }
}

#[test]
fn prod_check_and_c_archive_may_share_the_c_directory() {
    let c = Cache::new("prod-c");
    let mut s = c.lock();
    for rel in [
        "c/c-abcdef0123456789.rs",
        "c/libc_c_abcdef0123456789.a",
        "libgrüße-main-abcdef0123456789.rlib",
    ] {
        let path = c.0.join("caches/demo/prod").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "artifact").unwrap();
        s.record(&path, false, DAY).unwrap();
        assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 1, "{rel}");
        assert!(!path.exists());
    }
}

#[test]
fn active_executable_survives_wipe_and_automatic_collection_until_last_lease() {
    let c = Cache::new("lease");
    let path = c.artifact();
    let mut s = c.lock();
    s.record(&path, false, DAY).unwrap();
    let first = s.artifact(path.clone()).unwrap();
    let second = s.artifact(path.clone()).unwrap();
    drop(s);
    let s = c.lock();
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 0);
    drop(first);
    assert_eq!(s.collect(DAY, 3 * DAY, false).unwrap(), 0);
    assert!(second.path().exists());
    drop(second);
    assert_eq!(s.sweep(Collection::All, 3 * DAY).unwrap(), 1);
    assert!(!path.exists());
}

#[test]
fn active_library_survives_collection_until_publication_finishes() {
    let c = Cache::new("library-lease");
    for rel in [
        "dev/main/libmain-abcdef0123456789.rlib",
        "prod/libdemo-main-abcdef0123456789.rlib",
    ] {
        let path = c.0.join("caches/demo").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "library").unwrap();
        let mut build = c.lock();
        build.record(&path, false, DAY).unwrap();
        let output = build.artifact(path.clone()).unwrap();
        drop(build);
        let gc = c.lock();
        assert_eq!(gc.sweep(Collection::All, DAY).unwrap(), 0);
        assert_eq!(gc.sweep(Collection::Automatic(DAY), 3 * DAY).unwrap(), 0);
        assert_eq!(fs::read(output.path()).unwrap(), b"library");
        drop(output);
        assert_eq!(gc.sweep(Collection::All, 3 * DAY).unwrap(), 1);
        assert!(!path.exists());
    }
}

#[test]
fn wipe_and_rebuild_only_remove_exact_function_markers() {
    use crate::fingerprint::{ItemFingerprint, ModuleFingerprint, sync_markers};
    let c = Cache::new("function-backups");
    let dir = c.0.join("caches/demo/dev/main/fns");
    fs::create_dir_all(&dir).unwrap();
    let key = "abcdef0123456789";
    let backups = [
        "backup.main.body",
        ".main.head",
        "main.body.backup",
        "main.head.extra.body",
        "main-backup.head",
        "9main.body",
        ".head",
    ];
    let path = |stem: &str| dir.join(format!("{stem}.{key}.pfand"));
    for stem in backups {
        fs::write(path(stem), key).unwrap();
    }
    let mut s = c.lock();
    s.write_auxiliary(&path("Counter_inc2.body"), key.as_bytes())
        .unwrap();
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 1);
    assert!(!path("Counter_inc2.body").exists());
    for stem in backups {
        assert_eq!(fs::read_to_string(path(stem)).unwrap(), key);
    }

    let mut fp = ModuleFingerprint {
        module_head_hash: String::new(),
        module_body_hash: String::new(),
        items: vec![ItemFingerprint {
            name: "main".into(),
            head_hash: key.into(),
            body_hash: key.into(),
        }],
    };
    sync_markers(&dir, &fp, Some(&mut s)).unwrap();
    fp.items[0].body_hash = "1234567890abcdef".into();
    sync_markers(&dir, &fp, Some(&mut s)).unwrap();
    assert!(!path("main.body").exists());
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 2);
    for stem in backups {
        assert_eq!(fs::read_to_string(path(stem)).unwrap(), key);
    }
}

#[test]
fn copied_markers_and_probes_are_never_adopted_on_reuse_or_rebuild() {
    use crate::fingerprint::{ItemFingerprint, ModuleFingerprint, sync_markers};
    let c = Cache::new("unowned-auxiliary");
    let mut s = c.lock();
    let module = c.0.join("caches/demo-backup/dev/main_backup");
    let dir = module.join("fns");
    fs::create_dir_all(&dir).unwrap();
    let key = "abcdef0123456789";
    let marker = dir.join(format!("main.body.{key}.pfand"));
    fs::write(&marker, key).unwrap();
    let bytes = b"int example;";
    let probe = module
        .join("c")
        .join(format!("main_backup-{}.c", hash_hex(&[bytes])));
    fs::create_dir_all(probe.parent().unwrap()).unwrap();
    fs::write(&probe, bytes).unwrap();
    s.write_auxiliary(&probe, bytes).unwrap();
    assert!(s.write_auxiliary(&probe, b"not identical").is_err());
    let mut fp = ModuleFingerprint {
        module_head_hash: String::new(),
        module_body_hash: String::new(),
        items: vec![ItemFingerprint {
            name: "main".into(),
            head_hash: key.into(),
            body_hash: key.into(),
        }],
    };
    sync_markers(&dir, &fp, Some(&mut s)).unwrap();
    fp.items[0].body_hash = "1234567890abcdef".into();
    sync_markers(&dir, &fp, Some(&mut s)).unwrap();
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 2);
    assert_eq!(fs::read_to_string(marker).unwrap(), key);
    assert_eq!(fs::read(probe).unwrap(), bytes);
}

#[test]
fn edited_or_replaced_auxiliary_files_survive_wipe() {
    let c = Cache::new("replaced-auxiliary");
    let mut s = c.lock();
    let dir = c.0.join("caches/demo/dev/main/fns");
    fs::create_dir_all(&dir).unwrap();
    let key = "abcdef0123456789";
    let file = dir.join(format!("main.body.{key}.pfand"));
    s.write_auxiliary(&file, key.as_bytes()).unwrap();
    // Keep length, inode and mtime identical to exercise content verification.
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, "0000000000000000").unwrap();
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(!s.retire_marker(&file).unwrap());
    assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 0);
    assert_eq!(fs::read_to_string(file).unwrap(), "0000000000000000");
}
