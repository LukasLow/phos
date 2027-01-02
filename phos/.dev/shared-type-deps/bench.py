#!/usr/bin/env python3
"""Generate equal Phos/Go many-module workloads; no network or user cache access."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import time

parser = argparse.ArgumentParser()
parser.add_argument("baseline", type=Path)
parser.add_argument("candidate", type=Path)
parser.add_argument("work", type=Path, help="new, empty scratch directory")
parser.add_argument("--modules", type=int, nargs="+", default=[0, 16, 64, 128])
parser.add_argument("--functions", type=int, default=64)
parser.add_argument("--body-statements", type=int, default=8)
parser.add_argument("--reps", type=int, default=7)
parser.add_argument("--cold-reps", type=int, default=0)
args = parser.parse_args()
assert args.reps > 0 and args.functions > 0 and min(args.modules) >= 0 and args.body_statements > 0 and args.cold_reps >= 0
bins = [args.baseline.resolve(), args.candidate.resolve()]
work = args.work.resolve()
work.mkdir(exist_ok=False, parents=True)
def generate(root, count, funcs, body):
    p, g = root / "phos", root / "go"
    p.mkdir(parents=True)
    g.mkdir()
    pn, gn = [], []
    for i in range(max(count, 1)):
        name = f"mod{i:03}"
        pn.append(name)
        gn.append(name)
        statements, functions = [], []
        for j in range(funcs):
            statements.append(f"def f{j:03}(value Int) -> Int:\n    result := value\n" +
                f"    result = result + {j + 1}\n" * body + "    return result\n")
            functions.append(f"func F{j:03}(x int64) int64 {{ result := x; " +
                f"result = result + {j + 1}; " * body + "return result }")
        statements.append("def total() -> Int:\n    result := 0\n" + "".join(
            f"    result = result + f{j:03}(1)\n" for j in range(funcs)) + "    return result\n")
        functions.append("func Total() int64 { var result int64; " + "".join(
            f"result = result + F{j:03}(1); " for j in range(funcs)) + "return result }")
        if count == 0:
            # Truly single-module control with the same functions, no import graph.
            (p / "main.phos").write_text("\n".join(statements)
                + "\ndef main():\n    print(total())\n")
            (g / "main.go").write_text('package main\nimport "fmt"\n'
                + "\n".join(functions) + "\nfunc main(){fmt.Println(Total())}\n")
            (g / "go.mod").write_text("module bench.local/signatures\n\ngo 1.24\n")
            expected = str(funcs * (funcs+1)//2 * body + funcs)
            return p,g,expected
        (p / f"{name}.phos").write_text("\n".join(statements))
        (g / name).mkdir()
        (g / name / "funcs.go").write_text(f"package {name}\n\n" + "\n".join(functions) + "\n")
    # Use every function so the runtime output covers all signatures.
    source = "\n".join(f"import .{name}" for name in pn) + "\n\ndef main():\n    total := 0\n"
    source += "".join(f"    total = total + {name}:total()\n" for name in pn)
    (p / "main.phos").write_text(source + "    print(total)\n")
    source = 'package main\nimport (\n"fmt"\n' + "".join(f'"bench.local/signatures/{name}"\n' for name in gn) + ")\n"
    source += "func main() {\nvar total int64\n"
    source += "".join(f"total = total + {name}.Total()\n" for name in gn)
    (g / "main.go").write_text(source + "fmt.Println(total)\n}\n")
    (g / "go.mod").write_text("module bench.local/signatures\n\ngo 1.24\n")
    expected = str(count * (funcs * (funcs+1)//2 * body + funcs))
    return p,g,expected
def run(command, cwd, env, logdir, label):
    # Collect wall/RSS for each invocation, full stdout+stderr (including timings)
    # in permanent logs. GNU time reports max RSS of the measured invocation
    # (not allocator counts or simultaneous-worker aggregate RSS).
    logfile = logdir / f"{label}.log"
    timer = logdir / f"{label}.time"
    with logfile.open("wb") as file:
        begin = time.monotonic()
        command = list(map(str, command))
        if Path("/usr/bin/time").is_file():
            command = ["/usr/bin/time", "-f", "%e %M", "-o", str(timer), *command]
        result = subprocess.run(command, cwd=cwd, env=env,
                                stdout=file, stderr=subprocess.STDOUT)
        elapsed = time.monotonic() - begin
    if result.returncode:
        raise RuntimeError(f"{label} exited {result.returncode}: {logfile}")
    return elapsed
def verify(binary, cwd, expected):
    got = subprocess.check_output([str(binary)], cwd=cwd, text=True).strip()
    if got != expected:
        raise RuntimeError(f"wrong output: {binary}: {got!r} != {expected!r}")
def report(tag, values):
    print(f"{tag}: median={statistics.median(values):.4f}s range=[{min(values):.4f},{max(values):.4f}] n={len(values)}")
print(subprocess.check_output(["rustc", "--version"], text=True).strip())
print(subprocess.check_output(["go", "version"], text=True).strip())
print(os.uname(), "available CPUs", len(os.sched_getaffinity(0)))
for count in args.modules:
    root = work / str(count)
    root.mkdir()
    log = root / "logs"
    log.mkdir()
    p, g, expected = generate(root,count,args.functions,args.body_statements)
    envs = [dict(os.environ, PHOS_HOME=str(root / f"home{i}")) for i in range(2)]
    for env in envs:
        env.pop("PHOS_STDLIB", None)
    goenv = dict(os.environ, GOCACHE=str(root / "go-cache"), GOPROXY="off", GOSUMDB="off", GOTOOLCHAIN="local", GO111MODULE="on")
    outputs = [root / f"phos{i}" for i in range(2)]
    gocmd = ["go","build","-buildvcs=false","-o",str(root/"gobin"),"."]
    for i,b in enumerate(bins):
        run([b,"build","./main.phos","-p","prod","--lto","off","-o",outputs[i]],p,envs[i],log,f"prime{i}")
        verify(outputs[i],p,expected)
    run(gocmd,g,goenv,log,"go-prime")
    verify(root/"gobin",g,expected)
    for timings in [True,False]:
        results = [[],[]]
        go = []
        for rep in range(args.reps):
            for i in [rep%2,1-rep%2]:
                tail = ["--timings"] if timings else []
                results[i].append(run([bins[i],"build","./main.phos","-p","prod","--lto","off","-o",outputs[i],*tail],p,envs[i],log,f"warm-{timings}-{rep}-{i}"))
                verify(outputs[i],p,expected)
            if not timings:
                go.append(run(gocmd,g,goenv,log,f"go-warm-{rep}"))
        for i in range(2):
            report(f"{count} dependency modules x {args.functions} funcs x {args.body_statements} body statements variant {i} warm timings={timings}",results[i])
        if go: report(f"{count} go warm",go)
    if args.cold_reps:
        results = [[],[]]
        go = []
        for rep in range(args.cold_reps):
            for i in [rep%2,1-rep%2]:
                env = dict(os.environ,PHOS_HOME=str(root/f"cold-{rep}-{i}"))
                env.pop("PHOS_STDLIB", None)
                results[i].append(run([bins[i],"build","./main.phos","-p","prod","--lto","off","-o",outputs[i]],p,env,log,f"cold-{rep}-{i}"))
                verify(outputs[i],p,expected)
            # Cold application compiler cache, separate Go build cache per run;
            # standard-library rebuild costs are present, as for isolated Phos.
            genv = dict(goenv,GOCACHE=str(root/f"go-cold-{rep}"))
            go.append(run(gocmd,g,genv,log,f"go-cold-{rep}"))
        for i in range(2): report(f"{count} variant {i} cold",results[i])
        report(f"{count} go cold",go)
