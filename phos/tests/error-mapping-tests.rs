use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

use crate::fixture_root;

fn test_driver(tag: &str) -> (Driver, PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let cache = fixture_root()
        .join("phos/target/test-work")
        .join(format!("errtest-{tag}-{nanos}"));
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    (driver, cache)
}

fn check_error_file(rel: &str, tag: &str) -> String {
    let (driver, cache) = test_driver(tag);
    let path = fixture_root().join(rel);
    let err = driver
        .check(&path)
        .expect_err(&format!("{rel} must fail to compile"));
    let rendered = err.render();
    let _ = std::fs::remove_dir_all(&cache);
    rendered
}

#[test]
fn maps_type_mismatch_to_phos_line() {
    let out = check_error_file("examples/errors/01_type_mismatch.phos", "e01");
    assert!(out.contains("01_type_mismatch.phos:2"), "got:\n{out}");
    assert!(out.contains("Typfehler"), "got:\n{out}");
    assert!(out.contains("`Int`"), "got:\n{out}");
    assert!(out.contains("`Str`"), "got:\n{out}");
}

#[test]
fn maps_use_after_take_to_phos_lines() {
    let out = check_error_file("examples/errors/02_use_after_take.phos", "e02");
    assert!(out.contains("02_use_after_take.phos:14"), "got:\n{out}");
    assert!(out.contains("!take"), "got:\n{out}");
    assert!(out.contains("02_use_after_take.phos:13"), "got:\n{out}");
}

#[test]
fn maps_double_mut_borrow_to_phos() {
    let out = check_error_file("examples/errors/03_double_mut_borrow.phos", "e03");
    assert!(out.contains("03_double_mut_borrow.phos:11"), "got:\n{out}");
    assert!(out.contains("!mut"), "got:\n{out}");
}

#[test]
fn maps_missing_match_arm_to_phos() {
    let out = check_error_file("examples/errors/04_missing_match_arm.phos", "e04");
    assert!(out.contains("04_missing_match_arm.phos:7"), "got:\n{out}");
    assert!(out.contains("Color.Black"), "got:\n{out}");
    assert!(!out.contains("Color::Black"), "got:\n{out}");
}

#[test]
fn rejects_data_race_in_frontend() {
    let out = check_error_file("examples/errors/05_data_race.phos", "e05");
    assert!(out.contains("05_data_race.phos:"), "got:\n{out}");
    assert!(
        out.contains("wait:") && out.contains("äußere"),
        "got:\n{out}"
    );
}

#[test]
fn rejects_rust_let_mut_in_frontend() {
    let out = check_error_file("examples/errors/06_rust_syntax_rejected.phos", "e06");
    assert!(
        out.contains("06_rust_syntax_rejected.phos:2"),
        "got:\n{out}"
    );
    assert!(out.contains("kein `let`"), "got:\n{out}");
}

#[test]
fn maps_const_reassignment_to_phos_hint() {
    let out = check_error_file("examples/errors/07_const_reassign.phos", "e07");
    assert!(out.contains("07_const_reassign.phos:3"), "got:\n{out}");
    assert!(out.contains(":="), "got:\n{out}");
}

#[test]
fn maps_ambiguous_borrowed_return_lifetime_error() {
    let out = check_error_file("examples/errors/08_ambiguous_borrowed_return.phos", "e08");
    assert!(
        out.contains("08_ambiguous_borrowed_return.phos:3"),
        "got:\n{out}"
    );
    assert!(out.contains("!read"), "got:\n{out}");
    assert!(out.contains("Methoden mit `self`"), "got:\n{out}");
}

#[test]
fn maps_dangling_borrowed_return_error() {
    let out = check_error_file("examples/errors/09_dangling_borrowed_return.phos", "e09");
    assert!(
        out.contains("09_dangling_borrowed_return.phos:7"),
        "got:\n{out}"
    );
    assert!(out.contains("!read"), "got:\n{out}");
    assert!(out.contains("muss aus `self` stammen"), "got:\n{out}");
}

#[test]
fn maps_cross_module_type_error() {
    let out = check_error_file("examples/errors/cross_mod/main.phos", "ecross");
    assert!(out.contains("cross_mod/main.phos:4"), "got:\n{out}");
    assert!(out.contains("Typfehler"), "got:\n{out}");
    assert!(out.contains("`Int`"), "got:\n{out}");
    assert!(out.contains("`Str`"), "got:\n{out}");
}

#[test]
fn rejects_free_extern_outside_def_foreign() {
    let out = check_error_file("examples/errors/10_free_extern_rejected.phos", "e10");
    assert!(
        out.contains("10_free_extern_rejected.phos:3"),
        "got:\n{out}"
    );
    assert!(out.contains("def!rs"), "got:\n{out}");
    assert!(out.contains("def!c"), "got:\n{out}");
}

#[test]
fn rejects_bare_extern_without_path_or_dynamic() {
    let out = check_error_file(
        "examples/errors/11_extern_without_dynamic_rejected.phos",
        "e11",
    );
    assert!(
        out.contains("11_extern_without_dynamic_rejected.phos:4"),
        "got:\n{out}"
    );
    assert!(out.contains("!dynamic"), "got:\n{out}");
}

#[test]
fn rejects_c_block_inside_safe_def() {
    let out = check_error_file(
        "examples/errors/12_c_block_in_safe_def_rejected.phos",
        "e12",
    );
    assert!(
        out.contains("12_c_block_in_safe_def_rejected.phos:4"),
        "got:\n{out}"
    );
    assert!(out.contains("def!c"), "got:\n{out}");
}
