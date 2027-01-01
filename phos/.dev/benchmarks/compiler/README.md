# Local compiler measurements

This opt-in harness measures the compiler rather than repeatedly timing an
already-built application. It needs Python 3.11+, an explicitly selected,
already-built **trusted local** Phos executable, and its normal local Rust
toolchain. It installs nothing and does not change CI or package libraries.

From the repository root, choose an unused report path outside the checkout:

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m benchmarks.compiler.measure \
    --phos "$PWD/phos/target/debug/phos" \
    --report /tmp/phos-compiler-measurement.json \
    --repeat 1 --profile both --command all
```

The generated fixture contains a transitive local import, an executable with
known output and a test. Each profile/command/repetition has its own temporary
project and Phos cache. Warm unchanged inputs are not rewritten; the edit
changes only the helper. The series measures:

- Cold compiler cache, warm unchanged source, and clean baseline rebuild.
- Edited helper body with its retained warm cache and an independently empty
  edited cache.
- `check`, `build`, and `test` separately. For builds, the generated executable
  is run outside the measured compiler interval and compared to expected
  output. The fixed test passes on the baseline and must fail its specific
  assertion after the helper changes; a stale cached success or unrelated
  failure is invalid. The expected-negative sample records exit 1.

The phase/edit and graph-matrix experiments run compiler commands with
`--timings`. On the current compiler this serializes fingerprint calculation
and Rust code generation, so their whole-process wall times are instrumented
serial-mode observations, not ordinary parallel compiler throughput. The report
records the invocation mode in `compiler_timing_scope`. The separate import-cost
experiment below measures without `--timings`; do not combine these modes.

Cold means **empty compiler cache**, not a cold OS page cache. The report
records local compiler and harness digests, actual version strings, fixture
hashes, direct process wall time, observed phase/process/cache counters, and
raw stdout/stderr reads capped at 256 KiB per stream. The temporary spool
files can grow during the trusted local invocation until it exits or times
out; this is not a resource sandbox. Phase totals are not independent; linking is not
separately measured. Invalid output, unexpected failure, missing timing protocol or
timeout marks the sample invalid and excludes it from speed summaries. A
nonzero exit indicates an incomplete measurement. The script never overwrites
an existing report. Reports are local artifacts, not benchmark baselines to
commit. Timing results vary with hardware, load, and toolchain.

Run unit checks without compiling:

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m unittest discover -s phos/.dev/benchmarks/compiler -p 'test_*.py'
```

Further experiments can extend the fixture with large generated source sets,
many-module/chain graphs, signature and import changes, comments, and
compile-time constants. Native same-path inputs require an explicit
correctness regression before measuring cache speed. Independent runtime
loop workloads and package-specific comparisons belong in separate local
benchmarks; an archived measurement is not a substitute for a fresh run.

For the separate deterministic scalar workload (build intervals and native
program execution reported independently), see [local runtime measurements](../runtime/README.md).

## Warm local import-cost experiment

Run this separate opt-in matrix (the phase/edit harness above is unchanged):

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m benchmarks.compiler.import_cost \
    --phos "$PWD/phos/target/debug/phos" \
    --report /tmp/phos-import-cost.json \
    --repeat 2 --profile both --timeout 60
```

Four generated, dependency-free projects hold identical auxiliary local module files: a baseline without imports, one unused import, three unused imports, and one actually called import. They all print `7`. Each profile/variant is independently built and executed outside the measurement intervals, and a separate empty compiler cache supplies an exact emitted Rust reference for that same variant and profile. Each `check` and `emit` case then receives one explicit discarded warmup in its own isolated Phos cache; subsequent samples retain that cache and rotate variant order by repetition and command.

Every measured `check` must report successful checking of the expected module count (1, 2, 4 or 2); every `emit` must match its complete UTF-8 Rust reference exactly. These checks do not claim that Rust emitted for Dev is a standalone translation of every imported module. The report records whole command wall time, output byte lengths and output digests, compiler/harness/fixture identity, validation and warmup status, and valid-only timing summaries. No source is rewritten for warmups or samples; source bytes and modification markers are checked before and after each invocation. Incorrect output, changed source, failed command or timeout makes the report incomplete and never contributes a speed sample. It uses no package downloads, native FFI, external toolchain provisioning, CI, or cross-language comparison. The report is written exclusively to a new path outside the checkout; timing differences are local observations, not historical comparisons or performance promises.

## Generated local graph and edit matrix

A third opt-in harness covers generated source scales, different local import graph shapes and controlled source edits. It uses only deterministic ordinary Phos source:

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m benchmarks.compiler.graph_matrix \
    --phos "$PWD/phos/target/debug/phos" \
    --report /tmp/phos-graph-matrix.json \
    --case all --lines 1000 --graph-size 4 --profile both --command all
```

`scale` generates exactly 1000, 10000 or 100000 active source lines (`--lines`, default 1000) containing executable scalar statements, not comment padding. `many` and `chain` generate 4, 16 or 32 local modules (`--graph-size`, default 4) with fan-out or linear import structure. All three execute to `7`. Each case uses an isolated cache for cold and warm runs (the warm run reuses the cold cache), and a separate clean cache. The four further cases (`signature`, `import`, `comment`, `constant`) separately edit a function signature and caller, a local import target, a comment, or a compile-time module constant. Signature/import/constant changes the output from `7` to `8`; comment preserves `7`. A fixed test asserting `7` must therefore pass, or fail with the specific assertion in those edited cases. Each edit independently compares retained warm and separate clean-edited caches; unchanged source files are not rewritten. Existing body-edit experiment is unchanged. Choose a single case or command to keep large experiments manageable; `--repeat` is bounded to 1–3 and each process obeys the configured direct-process timeout.

The report records actual source identities, changed files, graph module counts, source size, timing protocol, compiler/process wall time, expected outputs and tested status. Builds execute the generated program separately from measured compiler time. Unchanged bytes and modification markers are checked around each command, and invalid/failed/timeout samples never enter valid-only summaries. This is a local synthetic graph/edit experiment, not evidence of compiler speedup, cross-language comparisons or old machine throughput. Reports are exclusive new files outside the checkout; no package network acquisition, CI, or native external source edits.
