# Local native runtime workload measurements

This opt-in experiment builds and runs one small deterministic scalar-integer
program with an explicitly chosen, already-built **trusted local** Phos
compiler and its normal local Rust toolchain. It needs Python 3.11+ and installs
nothing. From the repository root, choose an unused report path outside the
checkout:

```sh
python3 -B -m benchmarks.runtime.measure \
    --phos "$PWD/phos/target/debug/phos" \
    --report /tmp/phos-runtime-measurement.json \
    --repeat 1 --profile both --timeout 60
```

The fixture is a `List[Int]` containing eight repetitions of
`[0, 1, 7, 128, 255, 42, 128, 3]`. The eight independently checked formulas
are sum (4512), squares (796928), maximum (255), branch threshold (24),
shift threshold (24), nibble swap (4872), positive integer division (31312)
and adjacent XOR (6285). Every label/value must match exactly, not just a
combined checksum. The input digest uses the 64 values as bytes for a stable
representation, but the executed program uses signed scalar `Int` values; this
is not a byte-throughput benchmark. No library imports, native FFI, external
language comparison, or package install is required.

Each repetition/profile runs the same source with an empty Phos compiler
cache, a retained warm cache (source content and mtime checked), and an independent
empty clean cache. The compiled artifact is run **separately** after each
successful timed build. The report records compiler and harness digests,
fixture/input/artifact digests, exact expected outputs, observed compiler
phase/process/cache data, compiler process wall time, and program process wall
time. Compiler and program summaries are separate. A missing timing protocol,
incorrect output, failed command or timeout marks the sample invalid; only
valid samples appear in either speed summary. Nonzero exit means incomplete.
Cold means empty Phos cache, not cold OS page cache.

Program wall time includes process startup, all eight formulas and output; it
is not per-kernel execution throughput, and no performance threshold or claim
is provided. The project, build cache and empty external library directory
are temporary. The shared observation helper caps retained stdout/stderr reads
at 256 KiB per stream; its temporary spool files can grow while the trusted
process runs. The timeout covers the direct process, not all descendants.
This is not a resource or security sandbox. Reports are local artifacts, never
overwritten, should not be committed, and can vary with hardware, load and
local toolchain. No CI or automatic execution is added.

Run deterministic fixture and report validity unit checks without compiling:

```sh
python3 -B -m unittest discover -s benchmarks/runtime -p 'test_*.py'
```
