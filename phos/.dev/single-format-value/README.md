# Sole-value format conversion

Compare main, the static format-fragment optimization by itself, the candidate
and Go on 1,000,000 decimal conversions starting at runtime argument `11`.
Every program prints the same checksum. This timer excludes compilation;
all executables are warmed once and measured in rotating order.

From the repository root, build each compiler with the same Rust toolchain:

```sh
python3 phos/.dev/single-format-value/bench.py \
  --baseline /path/to/main/phos --fragment-baseline /path/to/fragments/phos \
  --candidate /path/to/candidate/phos --go "$(command -v go)" \
  --profile dev --reps 9 --workdir /tmp/single-format-dev
```

Repeat with `--profile prod --workdir /tmp/single-format-prod`. Workdirs must
not exist yet. Results include all wall-clock samples and binary sizes.
This measures the specific native string-conversion workload, not general
compiler speed or allocation counts.
