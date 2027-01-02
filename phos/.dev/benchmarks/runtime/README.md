# Local native runtime workload measurements

This opt-in experiment builds and runs one small deterministic scalar-integer
program with an explicitly chosen, already-built **trusted local** Phos
compiler and its normal local Rust toolchain. It needs Python 3.11+ and installs
nothing. From the repository root, choose an unused report path outside the
checkout:

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m benchmarks.runtime.measure \
    --phos "$PWD/phos/target/debug/phos" \
    --report /tmp/phos-runtime-measurement.json \
    --repeat 1 --profile both --timeout 60
```

The original fixture is a `List[Int]` containing eight repetitions of
`[0, 1, 7, 128, 255, 42, 128, 3]`. The original twenty-eight independently checked formulas
are sum (4512), squares (796928), maximum (255), branch threshold (24),
shift threshold (24), nibble swap (4872), positive integer division (31312)
adjacent XOR (6285), cubes (166801104), bit union (255), low bits (288),
weighted sum (882656), continuation-byte classification (16), clamp (5008),
odd sum (2128), sparse squared sum (262144), bit reversal (7080),
population count (152), variable shift (271888), Gray code (4656), constant remainder (1040),
Horner polynomial (1176388560), previous-byte-dependent division (52704)
and remainder (1384), adjacent dot product (400104), rising count (40),
big-endian pair sum (1158816), and biased squared difference (4923943).
Adjacent formulas use all 63 consecutive pairs without wrapping; the squared
difference adds 256 before squaring.
The second fixed 64-element mixed input includes ASCII boundary characters,
equal neighbors, tied and strict peaks, zero and high values. It adds seventeen
formulas: XOR (42), equal-byte count (3), digit count (20), ASCII lowercase sum
(5288), parity (31), transitions (58), moving average (4906), local peaks (7),
RGB luma (4900), big-endian triple sum (313568889), rolling hash (860842472),
FNV step from zero (2977811990), rotate/XOR (1082383843), smoothing (89),
modular checksum (5032), decimal digit accumulation (2293560073) and CRC-8 (137).
Five contrast outputs repeat XOR, equal-byte, digit, lowercase and transitions on
the original input to distinguish matching and nonmatching cases.

The third fixed 512-element input exercises five indexed traversal schedules
(reverse, strides 17 and 257, 64-row block transpose, gather). Each uses explicit
bounds checks and totals 79512. Five separate weighted order witnesses, using
the same traversal functions, produce distinct values: 20269904, 20832840,
20347720, 20569109, 20264400. This input also exercises modular checksum wrap
(13991). The report records all three named input digests and lengths; the
singular input fields retain the original input identity. There are 50
formulas, six contrasts and five order witnesses, or 61 exact output labels.
Every label/value must match exactly, not just a
combined checksum. Each input digest uses its byte values for a stable
representation, but the executed program uses signed scalar `Int` values; this
is not a byte-throughput benchmark. No library imports, native FFI, external
language comparison, or package install is required.

Each repetition/profile runs the same source with an empty Phos compiler
cache, a retained warm cache (source content and mtime checked), and an independent
empty clean cache. The compiled artifact is run **separately** after each
successful timed build. The report records compiler and harness digests,
fixture/input/artifact digests, exact expected outputs, observed compiler
phase/process/cache data, compiler process wall time, and program process wall
time. Compiler and program summaries are separate. Compiler intervals invoke
`--timings`; current Phos runs fingerprint calculation and Rust code generation
serially in this mode. This is recorded as `compiler_timing_scope`, not an
ordinary parallel compiler speed measurement. A missing timing protocol,
incorrect output, failed command or timeout marks the sample invalid; only
valid samples appear in either speed summary. Nonzero exit means incomplete.
Cold means empty Phos cache, not cold OS page cache.

Program wall time includes process startup, all fifty formulas, six contrasts,
five order witnesses and output; it is not per-kernel execution throughput, and reports for different workload
identities are not directly comparable. No performance threshold or claim
is provided. The project, build cache and empty external library directory
are temporary. The shared observation helper caps retained stdout/stderr reads
at 256 KiB per stream; its temporary spool files can grow while the trusted
process runs. The timeout covers the direct process, not all descendants.
This is not a resource or security sandbox. Reports are local artifacts, never
overwritten, should not be committed, and can vary with hardware, load and
local toolchain. No CI or automatic execution is added.

Run deterministic fixture and report validity unit checks without compiling:

```sh
PYTHONPATH="$PWD/phos/.dev" python3 -B -m unittest discover -s phos/.dev/benchmarks/runtime -p 'test_*.py'
```
