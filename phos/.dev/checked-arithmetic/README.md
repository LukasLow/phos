# Checked arithmetic comparison

This fixed, nonnegative recurrence performs 20,000,000 iterations. The
ordinary Phos program keeps its checked integer operations; the Go reference
performs equivalent overflow checks for this nonnegative input domain. Both
must print exactly `86228` and a newline.

Use two already-built trusted local Phos executables (baseline and candidate)
and a local Go compiler. Record their versions and commit IDs. From the
repository root, use a fresh results directory and copy the fixed inputs,
so neither compiler modifies tracked benchmark sources:

```sh
base=/absolute/path/to/baseline/phos
candidate=/absolute/path/to/candidate/phos
work="$PWD/phos/.dev/results/checked-arithmetic-local"
mkdir -p "$work"
cp phos/.dev/checked-arithmetic/{main.phos,main.go,measure.py} "$work/"
cd "$work"
for profile in dev prod; do
    PHOS_HOME="$work/home-baseline" "$base" build main.phos -p "$profile" -o "baseline-$profile.bin"
    PHOS_HOME="$work/home-candidate" "$candidate" build main.phos -p "$profile" -o "current-$profile.bin"
done
go build -trimpath -o go.bin main.go
python3 measure.py
```

Run the measurement on an otherwise idle Unix/Linux machine with locally
trusted executable files. The script checks exact output/status; it starts
with one warm-up per executable, then nine randomized interleaved serial
runs. Wall time includes process startup and stdout, not just the arithmetic
kernel. It records binary bytes, variation and attempted `wait4` max RSS;
identical inherited parent high-water marks are not meaningful memory
comparisons. No result or speedup is asserted by these reference programs.
