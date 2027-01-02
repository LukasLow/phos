#[path = "api-search.rs"]
mod api_search;
fn fixture_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}

fn cache_tree(profile: &std::path::Path) -> std::path::PathBuf {
    let trees: Vec<_> = std::fs::read_dir(profile)
        .unwrap()
        .map(Result::unwrap)
        .filter(|e| e.file_name().to_string_lossy().starts_with("tree-"))
        .collect();
    assert_eq!(trees.len(), 1, "{profile:?}");
    trees[0].path()
}

#[path = "api-tests.rs"]
mod api_tests;
#[path = "bench-tests.rs"]
mod bench_tests;
#[path = "bindings-tests.rs"]
mod bindings_tests;
#[path = "borrowed-list-callback.rs"]
mod borrowed_list_callback;
#[path = "build-tests.rs"]
mod build_tests;
#[path = "cache-gc.rs"]
mod cache_gc;
#[path = "callback-equality.rs"]
mod callback_equality;
#[path = "cli-project.rs"]
mod cli_project;
#[path = "codegen-tests.rs"]
mod codegen_tests;
#[path = "comptime-tests.rs"]
mod comptime_tests;
#[path = "concurrency-tests.rs"]
mod concurrency_tests;
#[path = "data-types-tests.rs"]
mod data_types_tests;
mod distribution;
mod editor;
#[path = "error-mapping-tests.rs"]
mod error_mapping_tests;
#[path = "errors-optionals-tests.rs"]
mod errors_optionals_tests;
#[path = "fmt-tests.rs"]
mod fmt_tests;
#[path = "graph-tests.rs"]
mod graph_tests;
#[path = "if-expressions.rs"]
mod if_expressions;
#[path = "imported-copy.rs"]
mod imported_copy;
#[path = "init-docs-tests.rs"]
mod init_docs_tests;
#[path = "lint-tests.rs"]
mod lint_tests;
#[path = "macro-project.rs"]
mod macro_project;
#[path = "macros-tests.rs"]
mod macros_tests;
#[path = "match-borrow-tests.rs"]
mod match_borrow_tests;
#[path = "module-access.rs"]
mod module_access;
#[path = "modules-tests.rs"]
mod modules_tests;
#[path = "object-blocks-tests.rs"]
mod object_blocks_tests;
#[path = "orelse-borrow-tests.rs"]
mod orelse_borrow_tests;
#[path = "ownership-tests.rs"]
mod ownership_tests;
#[path = "packages.rs"]
mod packages;
#[path = "parser-tests.rs"]
mod parser_tests;
#[path = "production-tests.rs"]
mod production_tests;
#[path = "recursive-copy.rs"]
mod recursive_copy;
#[path = "registry-tests.rs"]
mod registry_tests;
#[path = "resource-copyability-tests.rs"]
mod resource_copyability_tests;
#[path = "run-tests.rs"]
mod run_tests;
#[path = "stdlib-imports.rs"]
mod stdlib_imports;
#[path = "structural-generics.rs"]
mod structural_generics;
#[path = "test-list.rs"]
mod test_list;
#[path = "timings-tests.rs"]
mod timings_tests;
#[path = "toolchain-tests.rs"]
mod toolchain_tests;
#[path = "types-tests.rs"]
mod types_tests;
#[path = "units-tests.rs"]
mod units_tests;
#[path = "vecdeque-copy.rs"]
mod vecdeque_copy;
