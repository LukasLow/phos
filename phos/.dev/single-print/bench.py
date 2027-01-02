#!/usr/bin/env python3
"""Measure generated native single-argument print output."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

WORD = "Mira-0123456789-abcdefghij-ABCDEFGHIJKLMNOPQRSTUVWXYZ"
REPEATS = 200000
CASES = {
    "literal": (
        'def main():\n    for iteration in 0..200000:\n        print(' + json.dumps(WORD) + ')\n',
        'package main\nimport ("fmt"; "os")\nfunc main(){for i:=0;i<200000;i++ {fmt.Fprintln(os.Stdout, '+json.dumps(WORD)+')}}\n',
        [], (WORD + "\n").encode() * REPEATS,
    ),
    "string": (
        '''def!rs argument() -> Str:
    return rs() -> Str { std::env::args().nth(1).unwrap() }

def main():
    word := argument()
    for iteration in 0..200000:
        print(word)
''',
        '''package main
import (
    "fmt"
    "os"
)
func main() {
    word := os.Args[1]
    for iteration := 0; iteration < 200000; iteration++ {
        fmt.Fprintln(os.Stdout, word)
    }
}
''',
        [WORD],
        (WORD + "\n").encode() * REPEATS,
    ),
    "integer": (
        '''def!rs initial() -> Int:
    return rs() -> Int { std::env::args().nth(1).unwrap().parse::<i64>().unwrap() }

def main():
    seed := initial()
    for iteration in 0..200000:
        value Int := seed + iteration
        print(value)
''',
        '''package main
import (
    "fmt"
    "os"
    "strconv"
)
func main() {
    seed, err := strconv.ParseInt(os.Args[1], 10, 64)
    if err != nil { panic(err) }
    for iteration := int64(0); iteration < 200000; iteration++ {
        fmt.Fprintln(os.Stdout, seed + iteration)
    }
}
''',
        ["11"],
        "".join(f"{11+i}\n" for i in range(REPEATS)).encode(),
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
    for case, (phos_source, go_source, native_args, expected) in CASES.items():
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
            result = subprocess.run([str(binary), *native_args], cwd=cwd,
                                    capture_output=True, check=True,
                                    timeout=120)
            duration = (time.perf_counter_ns() - start) / 1e6
            if result.stdout != expected or result.stderr:
                raise RuntimeError(f"{who}/{case}: stdout mismatch or stderr: "
                                   f"expected {len(expected)} bytes, "
                                   f"got {len(result.stdout)}; {result.stderr[:1000]!r}")
            rows.append(dict(case=case, who=who, trial=trial,
                             profile=args.profile, iterations=REPEATS,
                             arguments=native_args, stdout_bytes=len(expected),
                             stdout_sha256=hashlib.sha256(expected).hexdigest(),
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
