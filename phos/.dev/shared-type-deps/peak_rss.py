#!/usr/bin/env python3
"""Linux per-child peak RSS on the primed fixture from bench.py, no timing claim."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('baseline', type=Path)
p.add_argument('candidate', type=Path)
p.add_argument('fixture', type=Path, help='one primed dependency-count directory from bench.py')
p.add_argument('--expected', required=True)
p.add_argument('--reps', type=int, default=3)
a = p.parse_args()
if a.reps < 3 or not hasattr(os, 'wait4'):
    p.error('requires POSIX wait4 and at least three samples')
fixture = a.fixture.resolve()
executables = [a.baseline.resolve(), a.candidate.resolve()]
os.chdir(fixture / 'phos')
rows = [[], []]
with tempfile.TemporaryDirectory() as logs:
    for i in range(a.reps):
        for variant in (i % 2, 1 - i % 2):
            env = dict(os.environ, PHOS_HOME=str(fixture / f'home{variant}'))
            env.pop('PHOS_STDLIB', None)
            result = fixture / f'phos{variant}'
            log = str(Path(logs) / f'{variant}.log')
            args = [str(executables[variant]), 'build', './main.phos', '-p', 'prod', '--lto', 'off', '-o', str(result)]
            actions = [(os.POSIX_SPAWN_OPEN, 1, log, os.O_CREAT | os.O_TRUNC | os.O_WRONLY, 0o600),
                       (os.POSIX_SPAWN_DUP2, 1, 2)]
            pid = os.posix_spawn(args[0], args, env, file_actions=actions)
            _, status, usage = os.wait4(pid, 0)
            if os.waitstatus_to_exitcode(status):
                raise RuntimeError(Path(log).read_text())
            if subprocess.check_output([str(result)], text=True).strip() != a.expected:
                raise RuntimeError('unexpected executable output')
            rows[variant].append(usage.ru_maxrss)
for name, data in zip(('main', 'candidate'), rows):
    print(name, 'Linux peak RSS KiB:', statistics.median(data), 'range', min(data), max(data), 'samples', data)
