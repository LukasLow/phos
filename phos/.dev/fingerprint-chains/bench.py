#!/usr/bin/env python3
"""Compare warm compiler checks and native builds on equal-size expression workloads."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time


def fixtures(directory, depth):
    functions = 8192 // depth
    directory.mkdir()
    (directory / "main.phos").write_text(
        "".join(
            f"def f{i}(value Int) -> Int:\n    return value"
            + " + 1" * depth + "\n\n"
            for i in range(functions)
        ) + "def main():\n    print(f0(1))\n",
        encoding="utf-8",
    )
    (directory / "main.go").write_text(
        'package main\nimport "fmt"\n'
        + "".join(
            f"func f{i}(value int) int {{ return value"
            + " + 1" * depth + " }\n"
            for i in range(functions)
        ) + "func main(){fmt.Println(f0(1))}\n",
        encoding="utf-8",
    )
    return functions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--go", type=Path, required=True)
    parser.add_argument("--workdir", type=Path, required=True,
                        help="New directory for caches, inputs and outputs")
    args = parser.parse_args()
    binaries = {name: getattr(args, name).resolve()
                for name in ("baseline", "candidate", "go")}
    root = args.workdir.resolve()
    root.mkdir()
    results = []
    for depth in (32, 64, 128, 256):
        cwd = root / str(depth)
        functions = fixtures(cwd, depth)

        def sample(who, operation, trial):
            env = {**os.environ, "PHOS_HOME": str(cwd / f"{who}-cache"),
                   "GOCACHE": str(root / "go-cache")}
            executable = cwd / f"{who}-native"
            if who == "go":
                command = [str(binaries[who]), "build", "-o",
                           str(executable), "main.go"]
            else:
                command = [str(binaries[who]),
                           "check" if operation.startswith("check") else "build",
                           "main.phos", "-p", "dev"]
                if operation == "check_timings":
                    command.append("--timings")
                if operation == "build":
                    command += ["-o", str(executable)]
            start = time.perf_counter_ns()
            result = subprocess.run(command, cwd=cwd, env=env,
                                    capture_output=True, text=True, check=True)
            wall_ms = (time.perf_counter_ns() - start) / 1e6
            output = result.stdout + "\n" + result.stderr
            phase = re.search(
                r"^timing fingerprint \d+ ([\d.]+) ([\d.]+)$",
                output, re.MULTILINE,
            )
            if operation == "check_timings" and trial >= 0:
                if ("cache-total check-module hits=1 misses=0 invalidated=0"
                        not in output or not phase):
                    raise RuntimeError(f"Expected warm check for {who}, depth {depth}")
            size = None
            if operation == "build":
                observed = subprocess.check_output([str(executable)], text=True).strip()
                if observed != str(depth + 1):
                    raise RuntimeError(f"Wrong output for {who}, depth {depth}: {observed}")
                size = executable.stat().st_size
            results.append({
                "who": who, "operation": operation, "depth": depth,
                "functions": functions, "trial": trial, "wall_ms": wall_ms,
                "fingerprint_ms": float(phase.group(1)) if phase else None,
                "fingerprint_exclusive_ms": float(phase.group(2)) if phase else None,
                "binary_bytes": size,
            })

        for who in ("baseline", "candidate"):
            sample(who, "check_timings", -1)
        for operation in ("check_timings", "check"):
            for trial in range(7):
                order = ("baseline", "candidate") if trial % 2 == 0 else ("candidate", "baseline")
                for who in order:
                    sample(who, operation, trial)
        for who in ("baseline", "candidate", "go"):
            sample(who, "build", -1)
        for trial in range(3):
            order = ("baseline", "candidate", "go") if trial % 2 == 0 else ("go", "candidate", "baseline")
            for who in order:
                sample(who, "build", trial)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
