#!/usr/bin/env python3
"""Compare serial test process execution and explicit bounded jobs; synthetic waits only."""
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
ap.add_argument("--cases",type=int,nargs="+",default=[8,16])
ap.add_argument("--wait-ms",type=int,default=200)
ap.add_argument("--reps",type=int,default=7)
ap.add_argument("--cold-reps",type=int,default=1)
a=ap.parse_args()
assert min(a.cases)>0 and a.wait_ms>=0 and a.reps>0 and a.cold_reps>=0
bins=[a.baseline.resolve(),a.candidate.resolve(),a.candidate.resolve()]
opts=[[],["--jobs","1"],["--jobs","2"]]
root=a.work.resolve()
root.mkdir(parents=True,exist_ok=False)
def generate(work,n):
    p,g=work/"phos",work/"go"
    p.mkdir(parents=True)
    g.mkdir()
    (p/"phos.toml").write_text('name = "parallel_tests_bench"\n')
    (g/"go.mod").write_text("module bench.local/paralleltests\n\ngo 1.24\n")
    ps='''def!rs pause(milliseconds Int):
    rs(milliseconds) {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds as u64));
    }
'''
    gs='package bench\nimport ("testing";"time";"fmt";"strings")\n'
    for i in range(n):
        name=f"case{i:03}"
        ps+=f'\ntest "{name}":\n    pause({a.wait_ms})\n    print("{name}")\n    assert stdout() == "{name}\\n"\n'
        # Go uses an explicit t.Parallel assertion, with -parallel as its
        # limit. It builds one test binary, unlike Phos, so runtime comparison
        # is contextual; each synthetic case performs the same wait.
        gs+=f'func TestCase{i:03}(t *testing.T) {{ t.Parallel(); time.Sleep({a.wait_ms}*time.Millisecond); var output strings.Builder; fmt.Fprintln(&output, "{name}"); if output.String() != "{name}\\n" {{ t.Fatal(output.String()) }} }}\n'
    (p/"main.phos").write_text(ps)
    (g/"main_test.go").write_text(gs)
    return p,g
def run(cmd,cwd,env,log,label):
    outlog=log/f"{label}.out"
    errlog=log/f"{label}.err"
    # GNU time max RSS is not simultaneous aggregate process memory.
    timer=Path("/usr/bin/time")
    command=([str(timer),"-f","%e %M","-o",str(log/f"{label}.time")] if timer.is_file() else [])+list(map(str,cmd))
    with outlog.open("wb") as stdout, errlog.open("wb") as stderr:
        start=time.monotonic()
        result=subprocess.run(command,cwd=cwd,env=env,stdout=stdout,stderr=stderr)
        elapsed=time.monotonic()-start
    if result.returncode:
        raise RuntimeError(f"{label} exited {result.returncode}: {errlog}")
    return elapsed,outlog.read_bytes(),errlog.read_text()
def verify_output(out,n):
    lines=out.decode().splitlines()
    names=[line.split()[1] for line in lines if line.startswith("ok ")]
    assert names==[f"case{i:03}" for i in range(n)],out
    assert lines[-1]==f"{n} Tests, 0 fehlgeschlagen",out
def report(label,values):
    print(f"{label}: median={statistics.median(values):.4f}s range=[{min(values):.4f},{max(values):.4f}] n={len(values)}",flush=True)
print(os.uname(),"CPU allowance",len(os.sched_getaffinity(0)),flush=True)
print(subprocess.check_output(["rustc","--version"],text=True).strip())
print(subprocess.check_output(["go","version"],text=True).strip())
for n in a.cases:
    work=root/str(n)
    work.mkdir()
    logs=work/"logs";logs.mkdir()
    p,g=generate(work,n)
    envs=[dict(os.environ,PHOS_HOME=str(work/f"home{i}")) for i in range(3)]
    for env in envs: env.pop("PHOS_STDLIB", None)
    genv=dict(os.environ,GOCACHE=str(work/"go-cache"),GOPROXY="off",GOSUMDB="off",GOTOOLCHAIN="local", GO111MODULE="on")
    outputs=[]
    for i,b in enumerate(bins):
        _,out,err=run([b,"test","main.phos",*opts[i]],p,envs[i],logs,f"prime-{i}")
        verify_output(out,n);outputs.append(out)
    assert outputs[0]==outputs[1]==outputs[2]
    for jobs in [1,2]:
        run(["go","test","-buildvcs=false","-count=1",f"-parallel={jobs}","."],g,genv,logs,f"go-prime-{jobs}")
    for mode,reps in [("warm",a.reps),("cold",a.cold_reps)]:
        if not reps:continue
        vals=[[],[],[]]
        go=[[],[]]
        for rep in range(reps):
            order=[rep%3,(rep+1)%3,(rep+2)%3]
            if rep%2:order.reverse()
            outputs={}
            for i in order:
                env=envs[i] if mode=="warm" else dict(os.environ,PHOS_HOME=str(work/f"cold-{rep}-{i}"))
                env.pop("PHOS_STDLIB", None)
                elapsed,out,err=run([bins[i],"test","main.phos",*opts[i]],p,env,logs,f"{mode}-{rep}-{i}")
                verify_output(out,n);outputs[i]=out;vals[i].append(elapsed)
            assert outputs[0]==outputs[1]==outputs[2]
            if mode=="warm":
                for j in [rep%2,1-rep%2]:
                    elapsed,_,_=run(["go","test","-buildvcs=false","-count=1",f"-parallel={j+1}","."],g,genv,logs,f"go-{rep}-{j}")
                    go[j].append(elapsed)
        for i in range(3):report(f"{n} tests x {a.wait_ms}ms {mode} Phos variant={i}",vals[i])
        if mode=="warm":
            for j in range(2):report(f"{n} tests Go contextual warm parallel={j+1}",go[j])
    # Optional serial timing and cache check, outside the measured runs:
    for i,b in enumerate(bins):
        _,out,err=run([b,"test","main.phos",*opts[i],"--timings"],p,envs[i],logs,f"serial-control-{i}")
        verify_output(out,n)
        assert f"cache-total build-dev-module hits={n} misses=0 invalidated=0" in err,err
