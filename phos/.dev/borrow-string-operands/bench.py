#!/usr/bin/env python3
"""Measure generated native string equality and concatenation loops."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

WORDS = ["Mira", "other", "different", "x"]
PHOS_ARGS = '''def!rs arguments() -> List[Str]:
    return rs() -> List[Str] { std::env::args().skip(1).collect() }

'''
GO_HEADER = '''package main
import (
    "fmt"
    "os"
)
'''
CASES = {
    "equality": (
        PHOS_ARGS + '''def main():
    words := arguments()
    count := 0
    for iteration in 0..250000:
        for word in words:
            if word == "Mira":
                count += 1
            if "different" != word:
                count += 1
    print(count)
''',
        GO_HEADER + '''func main() {
    words := os.Args[1:]
    count := 0
    for iteration := 0; iteration < 250000; iteration++ {
        for _, word := range words {
            if word == "Mira" { count++ }
            if "different" != word { count++ }
        }
    }
    fmt.Println(count)
}
''',
        "1000000",
    ),
    "concat": (
        PHOS_ARGS + '''def main():
    words := arguments()
    size := 0
    matches := 0
    for iteration in 0..250000:
        for word in words:
            joined := "prefix-" + word + "-suffix"
            size += len(joined)
            if joined == "prefix-Mira-suffix":
                matches += 1
    print(size, matches)
''',
        GO_HEADER + '''func main() {
    words := os.Args[1:]
    size, matches := 0, 0
    for iteration := 0; iteration < 250000; iteration++ {
        for _, word := range words {
            joined := "prefix-" + word + "-suffix"
            size += len(joined)
            if joined == "prefix-Mira-suffix" { matches++ }
        }
    }
    fmt.Println(size, matches)
}
''',
        "18750000 250000",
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
            if result.stdout.strip() != expected or result.stderr:
                raise RuntimeError(f"{who}/{case}: expected {expected!r}, "
                                   f"got {result.stdout!r} {result.stderr!r}")
            rows.append(dict(case=case, who=who, trial=trial,
                             profile=args.profile, iterations=250000,
                             words=WORDS, expected=expected,
                             binary_bytes=binary.stat().st_size,
                             wall_ms=duration))

        for who in tools:
            sample(who, -1)
        for trial in range(args.reps):
            order = ("baseline", "candidate", "go") if trial % 2 == 0 else (
                "go", "candidate", "baseline")
            for who in order:
                sample(who, trial)
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
