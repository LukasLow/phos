#!/usr/bin/env python3
"""Pair test runner wall-time samples on identical benign assertions."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

def generate(directory, excluded):
    directory.mkdir()
    phos = ["def helper(value Int) -> Int:", "    return value + 1", ""]
    go = ['package workload', 'import "testing"', 'func helper(value int) int { return value+1 }']
    names = [f"Selected{i:03}" for i in range(8)] + [f"Excluded{i:03}" for i in range(excluded)]
    for name in names:
        phos.append(f'test "{name}":')
        go.append(f'func Test{name}(t *testing.T) {{')
        for n in range(96):
            phos.append(f'    assert helper({n}) == {n+1}')
            go.append(f'    if helper({n}) != {n+1} {{ t.Fatal("wrong value") }}')
        phos.append("")
        go.append("}")
    (directory / "main.phos").write_text("\n".join(phos)+"\n", encoding="utf-8")
    (directory / "main_test.go").write_text("\n".join(go)+"\n", encoding="utf-8")

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ["baseline", "candidate", "go", "workdir"]:
        p.add_argument("--"+key, required=True, type=Path)
    p.add_argument("--profile", choices=["dev","prod"], default="dev")
    p.add_argument("--warm-reps", type=int, default=7)
    p.add_argument("--cold-reps", type=int, default=0,
                   help="Optional fresh Phos cache samples; Go warm reference remains separate")
    args = p.parse_args()
    root = args.workdir.resolve()
    root.mkdir()
    binaries = {name: getattr(args, name).resolve() for name in ("baseline","candidate","go")}
    rows = []
    for excluded in [0,32,128,256]:
        directory = root / str(excluded)
        generate(directory, excluded)
        def run(who, trial, cold=False):
            env = dict(os.environ)
            env.pop("PHOS_STDLIB", None)
            env["PHOS_HOME"] = str(directory / (f"{who}-cold-{trial}" if cold else f"{who}-warm"))
            env["GOCACHE"] = str(root / "go-warm-cache")
            if who == "go":
                cmd = [str(binaries[who]),"test","-count=1","-run","^TestSelected","-v","main_test.go"]
            else:
                cmd = [str(binaries[who]),"test","main.phos","--filter","Selected","-p",args.profile]
            start = time.perf_counter_ns()
            out = subprocess.run(cmd,cwd=directory,env=env,capture_output=True,text=True,check=True)
            wall = (time.perf_counter_ns()-start)/1e6
            if who == "go":
                lines = [line for line in out.stdout.splitlines() if line.startswith("--- PASS: TestSelected")]
                assert len(lines)==8, out.stdout
            else:
                lines = [line for line in out.stdout.splitlines() if line.startswith("ok Selected")]
                assert len(lines)==8 and "8 Tests, 0 fehlgeschlagen" in out.stdout, out.stdout
            rows.append(dict(excluded=excluded, selected=8, assertions_per_case=96, who=who,
                             trial=trial,cold=cold, profile=args.profile,wall_ms=wall))
        for who in ["baseline","candidate","go"]:
            run(who,-1)
        for trial in range(args.warm_reps):
            order = ["baseline","candidate","go"] if trial%2==0 else ["go","candidate","baseline"]
            for who in order:
                run(who,trial)
        for trial in range(args.cold_reps):
            order = ["baseline","candidate"] if trial%2==0 else ["candidate","baseline"]
            for who in order:
                run(who,trial,cold=True)
    print(json.dumps(rows,indent=2))
if __name__=="__main__":
    main()
