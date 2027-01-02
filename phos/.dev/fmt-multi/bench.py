#!/usr/bin/env python3
"""Only run on an isolated machine, after dev/prod builds of exact revisions."""
import argparse
import pathlib
import platform
import shutil
import statistics
import subprocess
import tempfile
import time
import random

p = argparse.ArgumentParser()
p.add_argument("baseline", type=pathlib.Path)
p.add_argument("serial", type=pathlib.Path)
p.add_argument("--parallel", type=pathlib.Path)
p.add_argument("--repeats", type=int, default=9)
a = p.parse_args()
gofmt = shutil.which("gofmt")
if a.repeats < 3:
    p.error("at least 3 repeats")
bins = {"main-single": a.baseline.resolve(), "candidate-serial": a.serial.resolve()}
if a.parallel:
    bins["candidate-four"] = a.parallel.resolve()
print(platform.platform(), platform.machine())
for name, path in bins.items():
    print(name, path, subprocess.check_output([path, "--version"], text=True).strip())
if gofmt:
    print(subprocess.check_output(["go", "version"], text=True).strip())
else:
    print("No Go formatter available; no comparator result.")
# Same number of branch constructs and files. Go and Phos formatting
# differ in scope, grammar and bytes; this is a scale control, not a race.
with tempfile.TemporaryDirectory(prefix="fmt-perf-") as directory:
    root = pathlib.Path(directory)
    for count, branches in [(1, 4), (32, 4), (128, 4), (1, 4000), (8, 4000)]:
        phos = [root / f"case{i}.phos" for i in range(count)]
        go = [root / f"case{i}.go" for i in range(count)]
        source = "".join(f"value{i} := if ready:\\n    {i}\\nelse:\\n    0\\n" for i in range(branches))
        # literal newline escapes converted below to keep generator readable
        source = source.replace("\\n", "\n")
        go_source = "package bench\nfunc example(ready bool) {\n" + "".join(
            f"value{i}:=0\nif ready {{\nvalue{i}={i}\n}} else {{\nvalue{i}=0\n}}\n_ = value{i}\n"
            for i in range(branches)
        ) + "}\n"
        for f in phos:
            f.write_text(source)
        for f in go:
            f.write_text(go_source)
        def run(name, check):
            if name == "go":
                commands = [[gofmt, "-l" if check else "-w", *go]]
            elif name == "main-single":
                commands = [[bins[name], "fmt", *(["--check"] if check else []), f] for f in phos]
            else:
                commands = [[bins[name], "fmt", *(["--check"] if check else []), *phos]]
            start = time.perf_counter_ns()
            outputs = [subprocess.run(cmd, capture_output=True, check=False) for cmd in commands]
            elapsed = (time.perf_counter_ns() - start) / 1e6
            expect = 1 if check and name != "go" else 0
            assert all(x.returncode == expect and not x.stderr for x in outputs), (name, outputs[:1])
            return elapsed, b"".join(x.stdout for x in outputs)
        names = list(bins) + (["go"] if gofmt else [])
        print(f"files={count}, branches/file={branches}, phos_bytes/file={len(source)}, go_bytes/file={len(go_source)}")
        for check in [True, False]:
            samples = {n: [] for n in names}
            expected = {}
            rng = random.Random(42)
            for repeat in range(a.repeats + 1):
                order = names[:]
                rng.shuffle(order)
                for n in order:
                    paths, contents = (go, go_source) if n == "go" else (phos, source)
                    for f in paths:
                        f.write_text(contents)
                    elapsed, stdout = run(n, check)
                    result = (stdout, tuple(f.read_bytes() for f in paths))
                    if check:
                        assert all(x == contents.encode() for x in result[1])
                    else:
                        assert all(x != contents.encode() for x in result[1])
                    key = "go" if n == "go" else "phos"
                    if key not in expected:
                        expected[key] = result
                    else:
                        assert result == expected[key], (n, check)
                    if repeat:
                        samples[n].append(elapsed)
            for n, data in samples.items():
                print("check" if check else "write", n, "ms median/min/max:",
                      round(statistics.median(data), 3), round(min(data), 3), round(max(data), 3), "samples:", data)
