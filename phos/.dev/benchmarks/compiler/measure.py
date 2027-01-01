"""Reproducible, opt-in measurements of a trusted local Phos compiler."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile
import time

# This package lives within phos/.dev/benchmarks/compiler in the checkout.
CHECKOUT_ROOT = Path(__file__).resolve().parents[4]
MAX_OUTPUT = 256 * 1024
COMPILER_TIMING_SCOPE = ("direct process wall time with --timings; current Phos runs "
                         "fingerprinting and Rust codegen serially in this mode")
NUMBER = r"[0-9]+(?:\.[0-9]+)?"
PHASE = re.compile(rf"timing (\S+) (\d+) ({NUMBER}) ({NUMBER})")
PROCESS = re.compile(r"process (\S+) attempted=(\d+) launched=(\d+) completed=(\d+) failed=(\d+)")
CACHE = re.compile(r"cache-total (\S+) hits=(\d+) misses=(\d+) invalidated=(\d+)")
WALL = re.compile(rf"Timings \(ms, wall\): ({NUMBER})")
CHECK_OK = re.compile(
    r"OK \[compiler_measurement\] \(main\.phos\) \| module: (\d+)/3 neu"
    r" \| rustc: \d+ ms \| cache: \d+(?:\.\d+)? (?:B|KB|MB)\n"
)


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def fixture_sources(changed=False):
    value = 8 if changed else 7
    return {
        "phos.toml": 'name = "compiler_measurement"\n',
        "helper.phos": f"def number() -> Int:\n    return {value}\n",
        "middle.phos": "from .helper import number\ndef wrapped() -> Int:\n    return number()\n",
        "main.phos": 'from .middle import wrapped\ndef main():\n    print(wrapped())\ntest "positive result":\n    assert wrapped() == 7\n',
    }


def fixture(root, changed=False):
    """Only trusted, generated source is executed; no external dependencies."""
    sources = fixture_sources(changed)
    joined = hashlib.sha256()
    for name, content in sorted(sources.items()):
        raw = content.encode("utf-8")
        path = root / name
        if not path.is_file() or path.read_bytes() != raw:
            path.write_bytes(raw)
        joined.update(name.encode("ascii") + b"\0" + raw + b"\0")
    return joined.hexdigest(), f"{8 if changed else 7}\n"


def source_snapshot(root, changed=False):
    sources = fixture_sources(changed)
    if {path.name for path in root.iterdir()} != sources.keys():
        return None
    mtimes = {}
    for name, content in sorted(sources.items()):
        raw = content.encode("utf-8")
        path = root / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size != len(raw):
            return None
        with path.open("rb") as stream:
            if stream.read(len(raw) + 1) != raw:
                return None
        mtimes[name] = path.stat().st_mtime_ns
    return mtimes


def observed(args, cwd, env, timeout):
    """Measure direct process wall time; read bounded output after completion."""
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        start = time.perf_counter_ns()
        process = subprocess.Popen(
            args, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
            stdout=stdout, stderr=stderr,
        )
        expired = False
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            expired = True
            process.kill()
            process.wait()
        elapsed = time.perf_counter_ns() - start
        overflow = stdout.tell() > MAX_OUTPUT or stderr.tell() > MAX_OUTPUT
        stdout.seek(0)
        stderr.seek(0)
        return {
            "returncode": process.returncode,
            "elapsed_ns": elapsed,
            "timeout": expired,
            "output_truncated": overflow,
            "stdout": stdout.read(MAX_OUTPUT).decode("utf-8", errors="replace"),
            "stderr": stderr.read(MAX_OUTPUT).decode("utf-8", errors="replace"),
        }


def timings(stderr):
    result = {"wall_ms": None, "phases": {}, "processes": {}, "cache": {}}
    for line in stderr.splitlines():
        if match := WALL.fullmatch(line):
            result["wall_ms"] = float(match[1])
        elif match := PHASE.fullmatch(line):
            result["phases"][match[1]] = {
                "calls": int(match[2]),
                "inclusive_ms": float(match[3]),
                "exclusive_ms": float(match[4]),
            }
        elif match := PROCESS.fullmatch(line):
            result["processes"][match[1]] = dict(zip(
                ("attempted", "launched", "completed", "failed"),
                map(int, match.groups()[1:]),
            ))
        elif match := CACHE.fullmatch(line):
            result["cache"][match[1]] = dict(zip(
                ("hits", "misses", "invalidated"),
                map(int, match.groups()[1:]),
            ))
    # A missing/unknown timing protocol is not a measured zero.
    return result if result["wall_ms"] is not None and result["phases"] else None


def healthy(sample):
    return not sample["timeout"] and not sample["output_truncated"] and sample["returncode"] == 0


def expected_check(sample):
    match = CHECK_OK.fullmatch(sample["stdout"].replace("\r\n", "\n"))
    return healthy(sample) and match is not None and int(match[1]) <= 3


def expected_test(sample, changed=False):
    if sample["timeout"] or sample["output_truncated"]:
        return False
    if changed:
        # Fixed test source must fail when only the helper changes. A stale
        # cached test that still passes is not a valid edited measurement.
        return (sample["returncode"] == 1
                and "1 Tests, 1 fehlgeschlagen" in sample["stdout"].splitlines()
                and "FAILED positive result (" in sample["stderr"]
                and "assert wrapped() == 7 fehlgeschlagen" in sample["stderr"])
    return (sample["returncode"] == 0
            and "1 Tests, 0 fehlgeschlagen" in sample["stdout"].splitlines())


def expected_program(sample, expected):
    return healthy(sample) and sample["stdout"].replace("\r\n", "\n") == expected


def environment(home, stdlib):
    env = os.environ.copy()
    env["PHOS_HOME"] = str(home)
    env["PHOS_STDLIB"] = str(stdlib)
    env.pop("PHOS_BIN", None)
    return env


def run_case(binary, root, stdlib, command, profile, timeout):
    project = root / "project"
    project.mkdir()
    artifact = root / "program.exe"
    baseline, baseline_output = fixture(project)
    current_changed = False
    current_snapshot = source_snapshot(project)
    if current_snapshot is None:
        raise RuntimeError("initial source identity failed")
    phases = [
        ("cold", "base", False),
        ("warm", "base", False),
        ("clean", "clean-base", False),
        ("edited_warm", "base", True),
        ("edited_clean", "clean-edited", True),
    ]
    rows = []
    for label, cache, changed in phases:
        if source_snapshot(project, current_changed) != current_snapshot:
            raise RuntimeError("source identity changed between samples")
        prior_snapshot = current_snapshot
        source_hash, expected = fixture(project, changed)
        current_snapshot = source_snapshot(project, changed)
        if current_snapshot is None or any(
                current_snapshot[name] != prior_snapshot[name]
                for name in prior_snapshot if name != "helper.phos" or changed == current_changed):
            raise RuntimeError("fixture edit changed unexpected source markers")
        current_changed = changed
        if artifact.exists():
            artifact.unlink()
        env = environment(root / cache, stdlib)
        args = [str(binary), command, "main.phos", "-p", profile, "--timings"]
        if command == "build":
            args += ["-o", str(artifact)]
        sample = observed(args, project, env, timeout)
        parsed = timings(sample["stderr"])
        source_ok = source_snapshot(project, changed) == current_snapshot
        validity = healthy(sample) and parsed is not None and source_ok
        if command == "check":
            validity = validity and expected_check(sample)
        elif command == "test":
            validity = parsed is not None and source_ok and expected_test(sample, changed)
            sample["expected_returncode"] = 1 if changed else 0
        elif command == "build":
            # The output must match the generated fixture, not merely exit 0.
            run = None
            if healthy(sample) and artifact.is_file() and not artifact.is_symlink():
                run = observed([str(artifact)], project, env, timeout)
            sample["program"] = run
            validity = (validity and run is not None and expected_program(run, expected)
                        and source_snapshot(project, changed) == current_snapshot)
        sample.update(
            phase=label, source_sha256=source_hash, profile=profile,
            command=command, timings=parsed, valid=bool(validity),
        )
        rows.append(sample)
        if not validity:
            # Keep invalid evidence, never present an invalid scenario as speed.
            break
    return rows, baseline, baseline_output


def summarize(rows):
    groups = {}
    for row in rows:
        key = (row["command"], row["profile"], row["phase"])
        groups.setdefault(key, []).append(row)
    result = []
    for (command, profile, phase), samples in sorted(groups.items()):
        values = [sample["elapsed_ns"] for sample in samples if sample["valid"]]
        result.append({
            "command": command, "profile": profile, "phase": phase,
            "valid_samples": len(values), "invalid_samples": len(samples) - len(values),
            "median_ns": statistics.median(values) if values else None,
            "min_ns": min(values) if values else None,
            "max_ns": max(values) if values else None,
        })
    return result


def absolute_file(value):
    path = Path(value)
    if not path.is_absolute() or not path.is_file():
        raise argparse.ArgumentTypeError("provide an absolute path to the existing local compiler")
    return path.resolve()


def report_path(value):
    path = Path(value)
    if not path.is_absolute() or not path.parent.is_dir() or os.path.lexists(path):
        raise argparse.ArgumentTypeError("report must be a new absolute file in an existing directory")
    return path


def arguments(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phos", required=True, type=absolute_file)
    parser.add_argument("--report", required=True, type=report_path)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 6))
    parser.add_argument("--timeout", type=int, default=60, choices=range(1, 121))
    parser.add_argument("--profile", choices=["dev", "prod", "both"], default="both")
    parser.add_argument("--command", choices=["check", "build", "test", "all"], default="all")
    return parser.parse_args(argv)


def main(argv=None):
    options = arguments(argv)
    # Exclusive creation reserves the caller-selected report. On a failure we
    # retain a structured error marker rather than overwriting another file.
    with options.report.open("x", encoding="utf-8") as destination:
        report = {"schema": 1, "cold_means": "empty Phos cache, not cold OS page cache",
                  "compiler_timing_scope": COMPILER_TIMING_SCOPE,
                  "samples": [], "complete": False}
        try:
            identity = digest(options.phos)
            report["compiler_sha256"] = identity
            report["harness_sha256"] = digest(Path(__file__).resolve())
            report["platform"] = {"os": platform.system(), "arch": platform.machine(),
                                  "python": platform.python_version()}
            with tempfile.TemporaryDirectory(prefix="phos-compiler-measure-") as work:
                root = Path(work).resolve()
                stdlib = root / "empty-stdlib"
                stdlib.mkdir()
                env = environment(root / "identity-cache", stdlib)
                for label, command in [("phos_version", [str(options.phos), "--version"]),
                                       ("rustc_version", ["rustc", "--version"])]:
                    result = observed(command, root, env, options.timeout)
                    if not healthy(result):
                        raise RuntimeError(f"{label} unavailable")
                    report[label] = result["stdout"].strip()
                commands = ["check", "build", "test"] if options.command == "all" else [options.command]
                profiles = ["dev", "prod"] if options.profile == "both" else [options.profile]
                complete = True
                for repetition in range(options.repeat):
                    for profile in profiles:
                        for command in commands:
                            case = root / f"{repetition}-{profile}-{command}"
                            case.mkdir()
                            rows, baseline, expected = run_case(
                                options.phos, case, stdlib, command, profile, options.timeout,
                            )
                            for row in rows:
                                row["repetition"] = repetition + 1
                                # Local report retains stdout/stderr but replaces
                                # temporary absolute paths with a stable token.
                                for channel in ("stdout", "stderr"):
                                    row[channel] = row[channel].replace(str(root), "<fixture>")
                                if row.get("program"):
                                    for channel in ("stdout", "stderr"):
                                        row["program"][channel] = row["program"][channel].replace(str(root), "<fixture>")
                            report["samples"].extend(rows)
                            report["baseline_sha256"] = baseline
                            report["baseline_output"] = expected
                            complete &= len(rows) == 5 and all(row["valid"] for row in rows)
                if digest(options.phos) != identity:
                    raise RuntimeError("compiler identity changed")
                report["complete"] = complete
        except (OSError, RuntimeError) as error:
            report["error"] = type(error).__name__
            for row in report["samples"]:
                row["valid"] = False
        report["summary"] = summarize(report["samples"])
        json.dump(report, destination, indent=2, ensure_ascii=False)
        destination.write("\n")
    return 0 if report["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
