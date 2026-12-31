# Local compiler measurements

This opt-in harness measures the compiler rather than repeatedly timing an
already-built application. It needs Python 3.11+, an explicitly selected,
already-built **trusted local** Phos executable, and its normal local Rust
toolchain. It installs nothing and does not change CI or package libraries.

From the repository root, choose an unused report path outside the checkout:

```sh
python3 -B benchmarks/compiler/measure.py \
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
python3 -B -m unittest discover -s benchmarks/compiler -p 'test_*.py'
```

Further experiments can extend the fixture with large generated source sets,
many-module/chain graphs, signature and import changes, comments, and
compile-time constants. Native same-path inputs require an explicit
correctness regression before measuring cache speed. Independent runtime
loop workloads and package-specific comparisons belong in separate local
benchmarks; an archived measurement is not a substitute for a fresh run.

For the separate deterministic scalar workload (build intervals and native
program execution reported independently), see [local runtime measurements](../runtime/README.md).
