#!/usr/bin/env python3
"""Measure generated native sole-value format conversion, including a borrowed-fragment baseline."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

WORDS = ["11"]
CASES = {
    "decimal-conversion": (
        '''def!rs seed() -> Int:
    return rs() -> Int { std::env::args().nth(1).unwrap().parse::<i64>().unwrap() }

def main():
    initial := seed()
    wanted := "12345"
    total Int := 0
    matches Int := 0
    for iteration in 0..1000000:
        value Int := initial + iteration
        text := f"{value}"
        total += len(text)
        if text == wanted:
            matches += 1
    print(total, matches)
''',
        '''package main
import (
    "fmt"
    "os"
    "strconv"
)
func main() {
    initial, err := strconv.ParseInt(os.Args[1], 10, 64)
    if err != nil { panic(err) }
    wanted := "12345"
    var total, matches int64
    for iteration := int64(0); iteration < 1000000; iteration++ {
        value := initial + iteration
        text := strconv.FormatInt(value, 10)
        total += int64(len(text))
        if text == wanted { matches++ }
    }
    fmt.Println(total, matches)
}
''',
        "5888955 1",
    ),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline", "fragment-baseline", "candidate", "go", "workdir"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--reps", type=int, default=9)
    parser.add_argument("--profile", choices=["dev", "prod"], default="prod")
    args = parser.parse_args()
    if args.reps < 3:
        parser.error("--reps must be >= 3")
    root = args.workdir.resolve()
    root.mkdir()
    tools = {n: getattr(args, n.replace("-", "_")).resolve()
             for n in ("baseline", "fragment-baseline", "candidate", "go")}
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
            if result.stdout.strip() != expected or result.stderr:
                raise RuntimeError(f"{who}/{case}: expected {expected!r}, "
                                   f"got {result.stdout!r} {result.stderr!r}")
            rows.append(dict(case=case, who=who, trial=trial,
                             profile=args.profile, iterations=1000000,
                             arguments=WORDS, expected=expected,
                             binary_bytes=binary.stat().st_size,
                             wall_ms=duration))

        for who in tools:
            sample(who, -1)
        for trial in range(args.reps):
            order = tuple(tools)
            offset = trial % len(order)
            order = order[offset:] + order[:offset]
            if trial // len(order) % 2:
                order = tuple(reversed(order))
            for who in order:
                sample(who, trial)
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
