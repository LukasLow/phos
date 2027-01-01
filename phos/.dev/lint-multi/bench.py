#!/usr/bin/env python3
"""Measure identical Phos source files using baseline N processes and batch modes."""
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
# Go lacks an equivalent to Phos local import-path rewrites. gofmt -s is an
# approximate source-rewrite scale comparison only, not a like-for-like race.
with tempfile.TemporaryDirectory(prefix="lint-perf-") as directory:
    root = pathlib.Path(directory).resolve()
    (root / "phos.toml").write_text('name = "bench"\n')
    (root / "local.phos").write_text("def answer() -> Int:\n    return 17\n")
    for count, funcs in [(1, 4), (32, 4), (128, 4), (1, 2000), (8, 2000)]:
        phos = [root / f"case{i}.phos" for i in range(count)]
        go = [root / f"case{i}.go" for i in range(count)]
        source = "import local\n\n" + "".join(
            f"def func{i}() -> Int:\n    return local.answer()\n\n" for i in range(funcs)
        )
        go_source = "package bench\n" + "".join(
            f"func func{i}() []struct{{a int}} {{\nreturn []struct{{a int}}{{struct{{a int}}{{a: 17}}}}\n}}\n"
            for i in range(funcs)
        )
        names = list(bins) + (["go-context"] if gofmt else [])
        print(f"files={count}, functions/file={funcs}, phos_bytes/file={len(source)}, go_bytes/file={len(go_source)}")
        for apply in [False, True]:
            samples = {n: [] for n in names}
            expected = {}
            rng = random.Random(42)
            for repeat in range(a.repeats + 1):
                order = names[:]
                rng.shuffle(order)
                for n in order:
                    is_go = n == "go-context"
                    paths, contents = (go, go_source) if is_go else (phos, source)
                    for f in paths:
                        f.write_text(contents)
                    if is_go:
                        commands = [[gofmt, "-s", "-w" if apply else "-l", *paths]]
                    else:
                        flags = ["--fix"] if apply else ["--fix", "--dry-run"]
                        if n == "main-single":
                            commands = [[bins[n], "lint", *flags, f] for f in paths]
                        else:
                            commands = [[bins[n], "lint", *flags, *paths]]
                    start = time.perf_counter_ns()
                    outputs = [subprocess.run(cmd, capture_output=True, check=True, cwd=root)
                               for cmd in commands]
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    assert all(not x.stderr for x in outputs), (n, outputs[:1])
                    if n == "main-single" and count > 1:
                        stdout = b"".join(str(path).encode() + b":" + line
                                          for path, out in zip(paths, outputs)
                                          for line in out.stdout.splitlines(keepends=True))
                    else:
                        stdout = b"".join(out.stdout for out in outputs)
                    result = stdout, tuple(f.read_bytes() for f in paths)
                    if not apply:
                        assert all(x == contents.encode() for x in result[1])
                        assert stdout, (n, "expected diagnostics")
                    else:
                        assert all(x != contents.encode() for x in result[1])
                    key = "go" if is_go else "phos"
                    if key not in expected:
                        expected[key] = result
                    else:
                        assert result == expected[key], (n, apply)
                    if repeat:
                        samples[n].append(elapsed)
            for n, data in samples.items():
                print("fix" if apply else "preview", n, "ms median/min/max:",
                      round(statistics.median(data), 3), round(min(data), 3), round(max(data), 3),
                      "samples:", data)
