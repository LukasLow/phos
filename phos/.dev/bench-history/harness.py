#!/usr/bin/env python3
"""Warm local CLI benchmark for baseline, serial, experimental, Go.
Prepare synthetic fixtures outside elapsed time; no external data/services.
"""
import argparse, json, os, pathlib, platform, re, statistics, subprocess, tempfile, time

p=argparse.ArgumentParser()
for name in ("baseline","serial","parallel","go"):
    p.add_argument("--"+name, required=True,type=pathlib.Path)
p.add_argument("--repeats",type=int,default=16)
p.add_argument("--scratch",type=pathlib.Path,default=None)
a=p.parse_args()
assert a.repeats>=8
bins={name:str(getattr(a,name).resolve(strict=True)) for name in ("baseline","serial","parallel","go")}
env0=os.environ.copy()
env0.pop("PHOS_STDLIB",None)
def invoke(cmd,cwd,env):
    result=subprocess.run(cmd,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=False)
    if result.returncode:
        raise RuntimeError(f"{cmd[0]} exited {result.returncode}: {result.stderr.decode(errors='replace')}")
    return result.stdout
def row(i):
    return f'{i:056x}\tFall: "case"\tProfil: "dev"\tMedian: 42 ns\n'.encode()
def canonical(i,samples):
    vals=[42] if samples==1 else [41,43]*(samples//2)
    return {
        "schema":"phos-bench-report-v1","phos_version":"test","rustc_version":"test",
        "os":"test","arch":"test","profile":"dev","metric":"median_wall_time",
        "unit":"ns","direction":"lower","run_id":f"{i:056x}",
        "cases":[{"name":"case","value":42,"measurement":{
            "schema":"phos-bench-v1","verified":True,"profile":"dev","phos_version":"test",
            "samples":samples,"samples_ns":vals,"reference_runs":1,"warmup_ms":0,
            "warmup_runs":0,"warmup_ns":0,"stdout_bytes":0,"stderr_bytes":0,
            "median_ns":42.0,"min_ns":min(vals),"max_ns":max(vals),"stddev_ns":0.0 if samples==1 else 1.0,
        }}]
    }
def metadata():
    try: affinity=sorted(os.sched_getaffinity(0))
    except AttributeError: affinity=None
    cpu_max=pathlib.Path("/sys/fs/cgroup/cpu.max")
    return {"os":platform.platform(),"cpu":platform.machine(),"python":platform.python_version(),
            "affinity":affinity,"os_cpu_count":os.cpu_count(),
            "cgroup_cpu_max":cpu_max.read_text().strip() if cpu_max.is_file() else None,
            "binaries":bins,"repeats":a.repeats}
results=[]
with tempfile.TemporaryDirectory(prefix="phos-bench-history-", dir=a.scratch) as root:
    root=pathlib.Path(root).resolve()
    project=root/"project"; project.mkdir()
    (project/"phos.toml").write_text('name = "historyfixture"\n')
    (project/"main.phos").write_text("def main():\n    print(42)\n")
    # Seed the genuine project identity once with baseline; excluded from timings.
    seed=root/"seed";seed.mkdir()
    invoke([bins["baseline"],"bench","main.phos","--samples","1","--warmup-ms","0","--json"],
           project,{**env0,"PHOS_HOME":str(seed)})
    markers=list((seed/"cache"/"runs"/"v1").glob("*/project-root"))
    if len(markers)!=1: raise RuntimeError(f"expected exactly one seed marker: {markers}")
    marker=markers[0]; key=marker.parent.name; marker_bytes=marker.read_bytes()
    if marker_bytes!=os.fsencode(project): raise RuntimeError("seed project marker mismatch")
    for samples in (1,1000):
        for entries in (1,100,1000):
            home=root/f"home-{samples}-{entries}"
            owner=home/"cache"/"runs"/"v1"/key
            bench=owner/"bench";bench.mkdir(parents=True)
            (owner/"project-root").write_bytes(marker_bytes)
            total=0
            for i in reversed(range(entries)):
                body=(json.dumps(canonical(i,samples),separators=(",",":"))+"\n").encode()
                (bench/f"{i:056x}.json").write_bytes(body)
                total+=len(body)
            (bench/".pending-ignored").write_text("not a report")
            expected=b"".join(row(i) for i in range(entries))
            cmds={name:([bins[name],str(project),str(bench)] if name=="go"
                          else [bins[name],"bench","--history"]) for name in bins}
            env={**env0,"PHOS_HOME":str(home),"PATH":str(root/"no-tools")}
            # Warm cache and verify every implementation emits identical bytes.
            for name in bins:
                for _ in range(2):
                    assert invoke(cmds[name],project,env)==expected,name
            timings={name:[] for name in bins}; orders=[]; names=list(bins)
            for repetition in range(a.repeats):
                offset=repetition%len(names)
                order=names[offset:]+names[:offset]
                if (repetition//len(names))%2: order.reverse()
                orders.append(order)
                for name in order:
                    start=time.perf_counter_ns()
                    out=invoke(cmds[name],project,env)
                    duration=time.perf_counter_ns()-start
                    assert out==expected,(name,entries,samples)
                    timings[name].append(duration)
            rss={}
            for name in bins:
                # A separate, untimed process overhead/RSS observation on Linux.
                if pathlib.Path("/usr/bin/time").is_file():
                    r=subprocess.run(["/usr/bin/time","-f","%M",*cmds[name]],cwd=project,env=env,
                                     stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True)
                    assert r.stdout==expected,name
                    match=re.search(rb"(?:^|\n)([0-9]+)\s*$",r.stderr)
                    if match: rss[name]=int(match.group(1))
            report={"entries":entries,"samples_per_report":samples,"input_bytes":total,"stdout_bytes":len(expected),
                    "timings_ns":timings,"order":orders,"peak_rss_kib_single_untimed":rss,
                    "summary_ns":{name:{"min":min(v),"median":statistics.median(v),"max":max(v)} for name,v in timings.items()}}
            results.append(report)
            print(json.dumps(report),flush=True)
print(json.dumps({"metadata":metadata(),"results":results,"comparison_scope":"warm valid canonical fixture, CLI includes spawn+capture; Go directed to archive + marker"}),flush=True)
