import json, os, platform, random, statistics, subprocess, time
from pathlib import Path
paths = ["baseline-dev.bin", "current-dev.bin", "baseline-prod.bin", "current-prod.bin", "go.bin"]
expected = b"86228\n"
if platform.system() != "Linux":
    raise SystemExit("This measurement uses Linux wait4 RSS units")
if Path("runtime-measurement.json").exists():
    raise SystemExit("runtime-measurement.json already exists; choose a fresh results directory")
try:
    original_affinity=sorted(os.sched_getaffinity(0))
    os.sched_setaffinity(0,{original_affinity[0]})
    affinity=sorted(os.sched_getaffinity(0))
except (OSError,AttributeError):
    original_affinity=affinity=None

def run(path):
    tick=time.perf_counter_ns()
    p=subprocess.Popen([str(Path(path).resolve())],stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    _,status,usage=os.wait4(p.pid,0)
    p.returncode=os.waitstatus_to_exitcode(status)
    elapsed=(time.perf_counter_ns()-tick)/1e6
    out=p.stdout.read(); err=p.stderr.read(); p.stdout.close(); p.stderr.close()
    if p.returncode or out!=expected or err:
        raise RuntimeError((path,p.returncode,out,err))
    return {"ms":elapsed,"maxrss_kib":usage.ru_maxrss}

load_start=os.getloadavg()
for path in paths: run(path)
rows={path:[] for path in paths}
rng=random.Random(20261231)
for _ in range(9):
    order=paths[:];rng.shuffle(order)
    for path in order: rows[path].append(run(path))
summary={path:{"median_ms":round(statistics.median(r["ms"] for r in data),3),"min_ms":round(min(r["ms"] for r in data),3),"max_ms":round(max(r["ms"] for r in data),3),"median_maxrss_kib":statistics.median(r["maxrss_kib"] for r in data),"bytes":Path(path).stat().st_size} for path,data in rows.items()}
report={"platform":platform.platform(),"affinity":affinity,"original_affinity":original_affinity,"load_start":load_start,"load_end":os.getloadavg(),"samples":rows,"summary":summary,"input_iterations":20000000,"expected_stdout":expected.decode(),"measurement_scope":"whole executable process wall time; maxrss via wait4; 1 warmup each, 9 randomized interleaved serial runs; no compiler build timings"}
with Path("runtime-measurement.json").open("x") as output:
    output.write(json.dumps(report, indent=2) + "\n")
print(json.dumps({"summary":summary,"affinity":affinity,"load_start":load_start,"load_end":report["load_end"]},indent=2))
