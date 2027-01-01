# Short literal string membership

Compare two compiler builds on the same six runtime arguments and 250,000
outer iterations. The Phos and Go programs produce the same checksum;
compilation is excluded from timed samples. Each binary is warmed once,
then baseline, candidate and Go order alternates across repetitions.

From the repository root, after building the baseline and candidate
compilers with the same Rust toolchain:

```sh
python3 phos/.dev/static-string-membership/bench.py \
  --baseline /path/to/baseline/phos --candidate /path/to/candidate/phos \
  --go "$(command -v go)" --profile dev --reps 9 --workdir /tmp/membership-dev
python3 phos/.dev/static-string-membership/bench.py \
  --baseline /path/to/baseline/phos --candidate /path/to/candidate/phos \
  --go "$(command -v go)" --profile prod --reps 9 --workdir /tmp/membership-prod
```

Each workdir must not exist yet. Results include all elapsed times and
binary sizes. Workload inputs include duplicates and distinct Unicode
normalization forms. This benchmark measures this specific native executable
workload, not general compiler speed or allocation counts.
