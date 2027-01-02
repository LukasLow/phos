#[path = "api/api.rs"]
pub mod api;
#[path = "ir/_rust.rs"]
pub mod ast;
#[path = "backend/rust/binary_arithmetic.rs"]
mod binary_arithmetic;
#[path = "backend/rust/binary_format.rs"]
mod binary_format;
#[path = "backend/rust/c_bridge.rs"]
pub mod c_bridge;
#[path = "cache/cache.rs"]
pub mod cache;
#[path = "cache/gc/collect.rs"]
pub mod cache_gc;
#[path = "compiler/06-types/checker.rs"]
pub mod checker;
#[path = "backend/rust/codegen.rs"]
pub mod codegen;
#[path = "compiler/07-comptime/comptime.rs"]
pub mod comptime;
#[path = "compiler/08-ownership/concurrency.rs"]
pub mod concurrency_check;
#[path = "compiler/08-ownership/copyability.rs"]
pub mod copyability;
#[path = "compiler/06-types/data_types.rs"]
mod data_types_check;
#[path = "diagnostics/diagnostics.rs"]
pub mod diagnostics;
#[path = "dotphos/_rust.rs"]
pub mod dotphos;
#[path = "compiler/pipeline.rs"]
pub mod driver;
#[path = "compiler/07-comptime/embed.rs"]
mod embed;
#[path = "stdlib/embedded.rs"]
pub mod embedded_stdlib;
#[path = "compiler/06-types/equality.rs"]
mod equality;
#[path = "compiler/06-types/errors.rs"]
pub mod errors_opt;
#[path = "cache/fingerprint.rs"]
pub mod fingerprint;
#[path = "formatter/fmt.rs"]
pub mod fmt;
#[path = "greenthreads/_rust.rs"]
mod greenthreads;
#[path = "compiler/07-comptime/hygiene.rs"]
mod hygiene;
#[allow(dead_code)]
#[path = "backend/rust/integer_words.rs"]
mod integer_words;
#[path = "compiler/07-comptime/interpreter.rs"]
mod interpreter;
#[path = "diagnostics/json.rs"]
pub mod json_mini;
#[path = "lexer/lexer.rs"]
pub mod lexer;
#[path = "lint/lint.rs"]
pub mod lint;
#[path = "manifest/_rust.rs"]
pub mod manifest;
#[path = "compiler/08-ownership/mutation.rs"]
mod mutation;
#[path = "ir/object_blocks.rs"]
pub mod object_blocks;
#[path = "compiler/08-ownership/ownership.rs"]
pub mod ownership;
#[path = "module/_rust.rs"]
pub mod packages;
#[path = "parser/parser.rs"]
pub mod parser;
#[path = "compiler/05-symbols/registry.rs"]
mod registry;
#[path = "compiler/06-types/requirements/requirements.rs"]
mod requirements;
#[path = "backend/rust/compile_runtime.rs"]
pub mod runtime;
#[path = "source/source.rs"]
pub mod source;
#[path = "diagnostics/span.rs"]
pub mod span;
#[path = "stdlib/files.rs"]
mod stdlib_files;
#[path = "stdlib/loader.rs"]
pub mod stdlib_loader;
#[path = "compiler/07-comptime/templ.rs"]
mod templ;
#[path = "testing/id.rs"]
pub mod test_id;
#[path = "compiler/timings.rs"]
pub mod timings;
#[path = "ir/types.rs"]
pub mod types;
#[path = "compiler/06-types/check.rs"]
pub mod types_check;
#[path = "compiler/06-types/unit_scale.rs"]
mod unit_scale;
#[path = "compiler/06-types/units.rs"]
pub mod units;
#[path = "backend/rust/unsigned.rs"]
mod unsigned;
#[path = "version.rs"]
pub mod version;
