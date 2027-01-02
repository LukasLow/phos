#!/usr/bin/env python3
"""Measure generated native borrowed short list call arguments."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

WORDS = ["11"]
CASES = {
    "borrowed-list-arg": (
        '''def!rs seed() -> Int:
    return rs() -> Int { std::env::args().nth(1).unwrap().parse::<i64>().unwrap() }

def sum_items(items Slice[Int]) -> Int:
    total Int := 0
    for item in items:
        total += item
    return total

def main():
    initial := seed()
    total Int := 0
    for iteration in 0..2000000:
        base Int := initial + iteration
        second Int := base + 1
        third Int := base + 2
        fourth Int := base + 3
        total += sum_items([base, second, third, fourth])
    print(total)
''',
        '''package main
import (
    "fmt"
    "os"
    "strconv"
)
func sumItems(items []int64) int64 {
    var total int64
    for _, item := range items {
        total += item
    }
    return total
}
func main() {
    initial, err := strconv.ParseInt(os.Args[1], 10, 64)
    if err != nil { panic(err) }
    var total int64
    for iteration := int64(0); iteration < 2000000; iteration++ {
        base := initial + iteration
        second := base + 1
        third := base + 2
        fourth := base + 3
        total += sumItems([]int64{base, second, third, fourth})
    }
    fmt.Println(total)
}
''',
        "8000096000000",
    ),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline", "candidate", "go", "workdir"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--reps", type=int, default=9)
    parser.add_argument("--profile", choices=["dev", "prod"], default="prod")
    args = parser.parse_args()
    if args.reps < 3:
        parser.error("--reps must be >= 3")
    root = args.workdir.resolve()
    root.mkdir()
    tools = {n: getattr(args, n).resolve() for n in ("baseline", "candidate", "go")}
    rows = []
    for case, (phos_source, go_source, expected) in CASES.items():
        cwd = root / case
        cwd.mkdir()
        (cwd / "main.phos").write_text(phos_source, encoding="utf-8")
        (cwd / "main.go").write_text(go_source, encoding="utf-8")
        for who, executable in tools.items():
            env = dict(os.environ)
            env.pop("PHOS_STDLIB", None)
            env["PHOS_HOME"] = str(cwd / (who + "-cache"))
            env["GOCACHE"] = str(root / "go-cache")
            path = cwd / (who + "-native")
            if who == "go":
                build = [str(executable), "build", "-o", str(path), "main.go"]
            else:
                build = [str(executable), "build", "main.phos", "-p", args.profile,
                         "-o", str(path)]
            subprocess.run(build, cwd=cwd, env=env, check=True,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)

        def sample(who, trial):
            binary = cwd / (who + "-native")
            start = time.perf_counter_ns()
            result = subprocess.run([str(binary), *WORDS], cwd=cwd,
                                    capture_output=True, text=True, check=True,
                                    timeout=120)
            duration = (time.perf_counter_ns() - start) / 1e6
            if result.stdout != expected + "\n" or result.stderr:
                raise RuntimeError(f"{who}/{case}: expected {expected!r}, "
                                   f"got {result.stdout!r} {result.stderr!r}")
            rows.append(dict(case=case, who=who, trial=trial,
                             profile=args.profile, iterations=2000000,
                             arguments=WORDS, expected=expected,
                             binary_bytes=binary.stat().st_size,
                             wall_ms=duration))

        for who in tools:
            sample(who, -1)
        for trial in range(args.reps):
            order = ["baseline", "candidate", "go"]
            if trial % 2: order.reverse()
            shift = trial % 3
            order = order[shift:] + order[:shift]
            for who in order:
                sample(who, trial)
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
