#!/usr/bin/env python3
"""Compare bounded leaf metadata checks on cold app, warm app, body edit, and chain."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import time

ap=argparse.ArgumentParser()
ap.add_argument("baseline",type=Path)
ap.add_argument("candidate",type=Path)
ap.add_argument("work",type=Path)
ap.add_argument("--modules",type=int,nargs="+",default=[8,16,32])
ap.add_argument("--shape",choices=["wide","chain","both"],default="both")
ap.add_argument("--functions",type=int,default=8)
ap.add_argument("--reps",type=int,default=7)
ap.add_argument("--empty-cache",action="store_true",help="also measure runtime bootstrap")
a=ap.parse_args()
assert min(a.modules)>0 and min(a.functions,a.reps)>0
bins=[p.resolve() for p in (a.baseline,a.candidate)]
root=a.work.resolve()
root.mkdir(parents=True,exist_ok=False)
def run(cmd,cwd,env,log,label):
    outlog=log/f"{label}.out"
    errlog=log/f"{label}.err"
    timer=Path("/usr/bin/time")
    command=([str(timer),"-f","%e %M","-o",str(log/f"{label}.time")] if timer.is_file() else [])+list(map(str,cmd))
    with outlog.open("wb") as stdout, errlog.open("wb") as stderr:
        start=time.monotonic()
        result=subprocess.run(command,cwd=cwd,env=env,stdout=stdout,stderr=stderr)
        elapsed=time.monotonic()-start
    if result.returncode:
        raise RuntimeError(f"{label} exited {result.returncode}: {errlog}")
    return elapsed,outlog.read_text(),errlog.read_text()
def generate(work,n,shape,rep):
    p,g=work/"phos",work/"go"
    p.mkdir(parents=True)
    g.mkdir()
    module=f"bench.local/metadata/{shape}{n}/r{rep:03}"
    (p/"phos.toml").write_text('name = "metadata_bench"\n')
    (g/"go.mod").write_text(f"module {module}\n\ngo 1.24\n")
    names=[]
    for i in range(n):
        name=f"part{i:03}"
        previous=names[-1] if names and shape=="chain" else None
        names.append(name)
        ps=[f"import .{previous}\n" if previous else ""]
        gs=[f"package {name}"]
        if previous:gs.append(f'import "{module}/{previous}"')
        for j in range(a.functions):
            ps.append(f"def f{j:03}(value Int) -> Int:\n    return value + {j+1}\n")
            gs.append(f"func F{j:03}(value int64) int64 {{ return value + {j+1} }}")
        start=f"{previous}:compute(value)" if previous else "value"
        gs_start=f"{previous}.Compute(value)" if previous else "value"
        ps.append(f"def compute(value Int) -> Int:\n    result := {start}\n"
                  + "".join(f"    result = f{j:03}(result)\n" for j in range(a.functions))
                  + "    return result\n")
        gs.append(f"func Compute(value int64) int64 {{ result := {gs_start}; "
                  + "".join(f"result = F{j:03}(result); " for j in range(a.functions))+"return result }")
        (p/f"{name}.phos").write_text("\n".join(ps))
        (g/name).mkdir()
        (g/name/"funcs.go").write_text("\n".join(gs)+"\n")
    imports=names if shape=="wide" else names[-1:]
    ps="\n".join(f"import .{name}" for name in imports)+"\n\ndef main():\n    result := 0\n"
    ps+="".join(f"    result = result + {name}:compute(1)\n" for name in imports)
    (p/"main.phos").write_text(ps+"    print(result)\n")
    gs='package main\nimport(\n"fmt"\n'+"".join(f'"{module}/{name}"\n' for name in imports)+")\nfunc main(){\nvar result int64\n"
    gs+="".join(f"result += {name}.Compute(1)\n" for name in imports)
    (g/"main.go").write_text(gs+"fmt.Println(result)\n}\n")
    expected=(n if shape=="wide" else 1)+n*a.functions*(a.functions+1)//2
    return p,g,expected

def report(label,values):
    print(f"{label}: median={statistics.median(values):.4f}s range=[{min(values):.4f},{max(values):.4f}] n={len(values)}",flush=True)
def exact_modules(out,new,total):
    expected=f"module: {new}/{total} neu"
    assert expected in out,(expected,out)
def verify(binary,cwd,expected):
    out=subprocess.check_output([str(binary)],cwd=cwd,text=True).strip()
    if out!=str(expected):raise RuntimeError(f"{binary} output {out!r} != {expected}")

print(os.uname(),"CPU allowance",len(os.sched_getaffinity(0)),flush=True)
print(subprocess.check_output(["rustc","--version"],text=True).strip())
print(subprocess.check_output(["go","version"],text=True).strip())
# Prime only dependencies; Go has no direct metadata-only CLI equivalent.
# Go measurements are contextual build/link times with identical application work.
prime=root/"prime"
prime.mkdir()
(prime/"trivial.phos").write_text("def main():\n    print(0)\n")
(prime/"go.mod").write_text("module bench.local/prime\n\ngo 1.24\n")
(prime/"main.go").write_text('package main\nimport "fmt"\nfunc main(){fmt.Println(0)}\n')
genv=dict(os.environ,GOCACHE=str(root/"go-cache"),GOPROXY="off",GOSUMDB="off",GOTOOLCHAIN="local", GO111MODULE="on")
run(["go","build","-buildvcs=false","-o",prime/"prime-go","."],prime,genv,prime,"go-prime")
shapes=["wide","chain"] if a.shape=="both" else [a.shape]
for shape in shapes:
    for n in a.modules:
        allvals={mode:[[],[]] for mode in ["cold","warm","body"]}
        gvals={mode:[] for mode in ["cold","warm","body"]}
        for rep in range(a.reps):
            work=root/f"{shape}-{n}-{rep}"
            work.mkdir()
            logs=work/"logs";logs.mkdir()
            p,g,expected=generate(work,n,shape,rep)
            envs=[dict(os.environ,PHOS_HOME=str(work/f"home{i}")) for i in range(2)]
            for env in envs: env.pop("PHOS_STDLIB", None)
            gocmd=["go","build","-buildvcs=false","-o",work/"gobin","."]
            if not a.empty_cache:
                for i,b in enumerate(bins):
                    run([b,"check","trivial.phos"],prime,envs[i],logs,f"prime-runtime-{i}")
            for mode,new in [("cold",n+1),("warm",0),("body",1)]:
                if mode=="body":
                    target=p/"part000.phos";source=target.read_text()
                    target.write_text(source.replace("return value + 1\n","return value + 2\n",1))
                    target=g/"part000"/"funcs.go";source=target.read_text()
                    target.write_text(source.replace("return value + 1 }","return value + 2 }",1))
                    expected+=1
                for i in [rep%2,1-rep%2]:
                    elapsed,out,_=run([bins[i],"check","main.phos"],p,envs[i],logs,f"{mode}-{i}")
                    exact_modules(out,new,n+1)
                    allvals[mode][i].append(elapsed)
                t,_,_=run(gocmd,g,genv,logs,f"go-{mode}")
                verify(work/"gobin",g,expected)
                gvals[mode].append(t)
                if mode=="warm":
                    # Serial instrumented cache/counter control outside measured ordinary runs.
                    for i,b in enumerate(bins):
                        _,out,err=run([b,"check","main.phos","--timings"],p,envs[i],logs,f"warm-serial-{i}")
                        exact_modules(out,0,n+1)
                        assert f"cache-total check-module hits={n+1} misses=0 invalidated=0" in err,err
            # One semantic control using both Phos binaries outside timings.
            if rep==0:
                for i,b in enumerate(bins):
                    run([b,"build","main.phos","-o",work/f"bin{i}"],p,envs[i],logs,f"verify-{i}")
                    verify(work/f"bin{i}",p,expected)
        for mode,values in allvals.items():
            for i in range(2):report(f"{shape} {n} modules {mode} Phos variant={i}",values[i])
            report(f"{shape} {n} modules {mode} Go build contextual",gvals[mode])
