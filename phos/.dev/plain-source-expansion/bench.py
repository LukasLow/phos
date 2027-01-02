#!/usr/bin/env python3
"""Measure ordinary no-@ source preparation, checks and native builds."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time


def fixtures(directory, functions):
    directory.mkdir()
    phos = []
    go = ['package main', 'import "fmt"', '']
    for i in range(functions):
        phos += [f"def f{i}(value Int) -> Int:", "    result := value"]
        phos += ["    result += 1"] * 32
        phos += ["    return result", ""]
        go += [f"func f{i}(value int) int {{", "    result := value"]
        go += ["    result += 1"] * 32
        go += ["    return result", "}", ""]
    phos += ["def main():", f"    print(f0(1), f{functions-1}(1))"]
    go += [f"func main(){{fmt.Println(f0(1), f{functions-1}(1))}}"]
    (directory / "main.phos").write_text("\n".join(phos)+"\n", encoding="utf-8")
    (directory / "main.go").write_text("\n".join(go)+"\n", encoding="utf-8")
    return (directory / "main.phos").stat().st_size


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ["baseline", "candidate", "go", "workdir"]:
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--warm-reps", type=int, default=7)
    parser.add_argument("--warm-build-reps", type=int, default=3)
    parser.add_argument("--cold-build-reps", type=int, default=0,
                        help="Fresh Phos cache per sample; Go warm reference remains separate")
    parser.add_argument("--profile", choices=["dev", "prod"], default="dev")
    args = parser.parse_args()
    binaries = {name: getattr(args, name).resolve() for name in ("baseline", "candidate", "go")}
    root = args.workdir.resolve()
    root.mkdir()
    results = []
    for functions in (32, 128, 512):
        cwd = root / str(functions)
        source_size = fixtures(cwd, functions)

        def sample(who, operation, trial, cold=False):
            env = dict(os.environ)
            env.pop("PHOS_STDLIB", None)
            env["PHOS_HOME"] = str(cwd / (f"{who}-cold-{trial}" if cold else f"{who}-warm"))
            env["GOCACHE"] = str(root / "go-warm-cache")
            executable = cwd / f"{who}-native"
            if who == "go":
                command = [str(binaries[who]), "build", "-o", str(executable), "main.go"]
            else:
                command = [str(binaries[who]), "check" if operation.startswith("check") else "build",
                           "main.phos", "-p", args.profile]
                if operation == "check_timings":
                    command.append("--timings")
                if operation == "build":
                    command += ["-o", str(executable)]
            start = time.perf_counter_ns()
            result = subprocess.run(command, cwd=cwd, env=env, capture_output=True,
                                    text=True, check=True)
            wall_ms = (time.perf_counter_ns() - start) / 1e6
            output = result.stdout + "\n" + result.stderr
            phase = re.search(r"^timing source-expansion \d+ ([\d.]+) ([\d.]+)$",
                              output, re.MULTILINE)
            if operation == "check_timings" and trial >= 0:
                assert "cache-total check-module hits=1 misses=0 invalidated=0" in output and phase, output[:1000]
            size = None
            if operation == "build":
                observed = subprocess.check_output([str(executable)], text=True).strip()
                if observed != "33 33":
                    raise RuntimeError(f"{who}, {functions} functions: wrong output {observed}")
                size = executable.stat().st_size
            results.append(dict(who=who, operation=operation, functions=functions,
                                source_bytes=source_size, trial=trial, cold=cold,
                                profile=args.profile, wall_ms=wall_ms,
                                source_expansion_ms=float(phase.group(1)) if phase else None,
                                source_expansion_exclusive_ms=float(phase.group(2)) if phase else None,
                                binary_bytes=size))

        for who in ("baseline", "candidate"):
            sample(who, "check_timings", -1)
        for operation in ("check_timings", "check"):
            for trial in range(args.warm_reps):
                order = ("baseline", "candidate") if trial % 2 == 0 else ("candidate", "baseline")
                for who in order:
                    sample(who, operation, trial)
        for who in ("baseline", "candidate", "go"):
            sample(who, "build", -1)
        for trial in range(args.warm_build_reps):
            order = ("baseline", "candidate", "go") if trial % 2 == 0 else ("go", "candidate", "baseline")
            for who in order:
                sample(who, "build", trial)
        for trial in range(args.cold_build_reps):
            order = ("baseline", "candidate") if trial % 2 == 0 else ("candidate", "baseline")
            for who in order:
                sample(who, "build", trial, cold=True)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
