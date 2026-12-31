"""Opt-in synthetic local compiler graph and edit measurements."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import statistics
import tempfile

from benchmarks.compiler import measure

CASES = ("scale", "many", "chain", "signature", "import", "comment", "constant")
EDITS = frozenset(CASES[3:])
COMMANDS = ("check", "build", "test")
LINE_SCALES = (1000, 10000, 100000)
GRAPH_SIZES = (4, 16, 32)
CHECK_OK = re.compile(
    r"OK \[graph_matrix\] \(main\.phos\) \| module: (\d+)/(\d+) neu"
    r" \| rustc: \d+ ms \| cache: \d+(?:\.\d+)? (?:B|KB|MB)\n"
)
MAIN = ('def main():\n    print(wrapped())\n'
        'test "positive result":\n    assert wrapped() == 7\n')


def sources(case, lines, modules, edited=False):
    """Return fixed source inputs, independent expected output and graph count."""
    if case not in CASES or lines not in LINE_SCALES or modules not in GRAPH_SIZES:
        raise ValueError("unsupported fixture size or case")
    if edited and case not in EDITS:
        raise ValueError("case has no edit")
    files = {"phos.toml": 'name = "graph_matrix"\n'}
    expected = 7
    if case == "scale":
        # Exactly the requested number of active source lines. The repeated
        # scalar statements are executable, not padding or input comments.
        count = lines - len(MAIN.splitlines()) - 3
        files["main.phos"] = ("def wrapped() -> Int:\n    total := 0\n"
                              + "    total = total + 1\n" * count
                              + f"    return total - {count} + 7\n" + MAIN)
        graph_count = 1
    elif case == "many":
        imports, terms = [], []
        for i in range(modules):
            name = f"node_{i:04d}"
            files[f"{name}.phos"] = "def part() -> Int:\n    return 1\n"
            imports.append(f"import .{name}\n")
            terms.append(f"{name}:part()")
        files["main.phos"] = ("".join(imports) + "def wrapped() -> Int:\n    return "
                              + " + ".join(terms) + f" - {modules} + 7\n" + MAIN)
        graph_count = modules + 1
    elif case == "chain":
        for i in range(modules):
            name = f"node_{i:04d}"
            files[f"{name}.phos"] = (
                "def part() -> Int:\n    return 7\n" if i == 0 else
                f"import .node_{i-1:04d} as previous\n"
                "def part() -> Int:\n    return previous:part()\n"
            )
        files["main.phos"] = (f"import .node_{modules-1:04d} as last\n"
                              "def wrapped() -> Int:\n    return last:part()\n" + MAIN)
        graph_count = modules + 1
    else:
        files["main.phos"] = "from .middle import wrapped\n" + MAIN
        files["middle.phos"] = "from .helper import number\ndef wrapped() -> Int:\n    return number()\n"
        files["helper.phos"] = "def number() -> Int:\n    return 7\n"
        graph_count = 3
        if case == "signature" and edited:
            files["helper.phos"] = "def number(input Int) -> Int:\n    return input + 1\n"
            files["middle.phos"] = "from .helper import number\ndef wrapped() -> Int:\n    return number(7)\n"
            expected = 8
        elif case == "import":
            files["alternate.phos"] = "def number() -> Int:\n    return 8\n"
            if edited:
                files["middle.phos"] = files["middle.phos"].replace(".helper", ".alternate")
                expected = 8
        elif case == "comment":
            files["helper.phos"] = ("# edited marker\n" if edited else "# initial marker\n") + files["helper.phos"]
        elif case == "constant":
            files["helper.phos"] = f"VALUE Int := {8 if edited else 7}\ndef number() -> Int:\n    return VALUE\n"
            expected = 8 if edited else 7
    return files, f"{expected}\n", graph_count


def snapshot(project, files):
    if {p.name for p in project.iterdir()} != files.keys():
        return None
    joined = hashlib.sha256()
    mtimes = {}
    for name, content in sorted(files.items()):
        raw = content.encode("utf-8")
        path = project / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size != len(raw):
            return None
        with path.open("rb") as stream:
            if stream.read(len(raw) + 1) != raw:
                return None
        joined.update(name.encode("ascii") + b"\0" + raw + b"\0")
        mtimes[name] = path.stat().st_mtime_ns
    return joined.hexdigest(), mtimes


def write_sources(project, files, previous=None):
    """Materialize only changed files, refusing unexpected preexisting changes."""
    if previous is None:
        project.mkdir()
    elif snapshot(project, previous) is None or files.keys() != previous.keys():
        raise RuntimeError("source tree changed before edit")
    for name, content in files.items():
        if previous is None or previous[name] != content:
            (project / name).write_bytes(content.encode("utf-8"))
    value = snapshot(project, files)
    if value is None:
        raise RuntimeError("fixture identity failed")
    return value


def plan(case):
    phases = [("cold", "base", False), ("warm", "base", False), ("clean", "clean-base", False)]
    if case in EDITS:
        phases += [("edited_warm", "base", True), ("edited_clean", "clean-edited", True)]
    return phases


def valid_check(sample, count):
    match = CHECK_OK.fullmatch(sample["stdout"].replace("\r\n", "\n"))
    return (measure.healthy(sample) and match is not None
            and int(match[2]) == count and int(match[1]) <= count)


def valid_program(sample, expected):
    return measure.expected_program(sample, expected) and sample["stderr"] == ""


def summarize(rows):
    groups = {}
    for row in rows:
        key = (row["case"], row["command"], row["profile"], row["phase"])
        groups.setdefault(key, []).append(row)
    result = []
    for (case, command, profile, phase), group in sorted(groups.items()):
        values = [row["elapsed_ns"] for row in group if row["valid"]]
        result.append(dict(case=case, command=command, profile=profile, phase=phase,
                           valid_samples=len(values), invalid_samples=len(group) - len(values),
                           median_ns=statistics.median(values) if values else None,
                           min_ns=min(values) if values else None, max_ns=max(values) if values else None))
    return result


def run_case(binary, root, stdlib, case, command, profile, lines, modules, timeout):
    project = root / "project"
    artifact = root / "program.exe"
    baseline, _, _ = sources(case, lines, modules)
    current = baseline
    identity = write_sources(project, baseline)
    rows = []
    for phase, cache, edited in plan(case):
        changed, expected, graph_count = sources(case, lines, modules, edited)
        if snapshot(project, current) != identity:
            raise RuntimeError("source identity changed between samples")
        changed_names = sorted(name for name in current if changed[name] != current[name])
        if changed != current:
            old_identity = identity
            identity = write_sources(project, changed, current)
            if identity[0] == old_identity[0] or any(
                    identity[1][name] != old_identity[1][name] for name in current if name not in changed_names):
                raise RuntimeError("edit changed unrelated file markers")
            current = changed
        if artifact.is_symlink():
            raise RuntimeError("unexpected artifact link")
        if artifact.exists():
            artifact.unlink()
        env = measure.environment(root / cache, stdlib)
        args = [str(binary), command, "main.phos", "-p", profile, "--timings"]
        if command == "build":
            args += ["-o", str(artifact)]
        sample = measure.observed(args, project, env, timeout)
        parsed = measure.timings(sample["stderr"])
        valid = (parsed is not None and snapshot(project, current) == identity
                 and type(sample["elapsed_ns"]) is int and sample["elapsed_ns"] > 0
                 and all("\ufffd" not in sample[key] for key in ("stdout", "stderr")))
        row = dict(case=case, command=command, profile=profile, phase=phase,
                   source_sha256=identity[0], changed_files=changed_names, graph_modules=graph_count,
                   expected_stdout=expected, source_files=len(current),
                   source_lines=sum(value.count("\n") for name, value in current.items() if name.endswith(".phos")),
                   returncode=sample["returncode"], elapsed_ns=sample["elapsed_ns"],
                   timeout=sample["timeout"], output_truncated=sample["output_truncated"], timings=parsed)
        if command == "check":
            valid &= valid_check(sample, graph_count)
        elif command == "test":
            valid &= measure.expected_test(sample, expected != "7\n")
            row["expected_returncode"] = 1 if expected != "7\n" else 0
        else:
            valid &= measure.healthy(sample) and artifact.is_file() and not artifact.is_symlink()
            if valid:
                digest = measure.digest(artifact)
                run = measure.observed([str(artifact)], project, env, timeout)
                valid &= (valid_program(run, expected) and snapshot(project, current) == identity
                          and artifact.is_file() and not artifact.is_symlink() and measure.digest(artifact) == digest)
                row["artifact_sha256"] = digest
                row["program_output_matches"] = bool(valid)
                row["program_returncode"] = run["returncode"]
        row["valid"] = bool(valid)
        rows.append(row)
        if not valid:
            break
    return rows


def arguments(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phos", required=True, type=measure.absolute_file)
    parser.add_argument("--report", required=True, type=measure.report_path)
    parser.add_argument("--case", choices=(*CASES, "all"), default="all")
    parser.add_argument("--lines", type=int, choices=LINE_SCALES, default=1000)
    parser.add_argument("--graph-size", type=int, choices=GRAPH_SIZES, default=4)
    parser.add_argument("--profile", choices=("dev", "prod", "both"), default="both")
    parser.add_argument("--command", choices=(*COMMANDS, "all"), default="all")
    parser.add_argument("--repeat", type=int, choices=range(1, 4), default=1)
    parser.add_argument("--timeout", type=int, choices=range(1, 121), default=60)
    options = parser.parse_args(argv)
    if options.report.parent.resolve().is_relative_to(Path(__file__).resolve().parents[2]):
        parser.error("report must be outside the checkout")
    return options


def main(argv=None):
    options = arguments(argv)
    with options.report.open("x", encoding="utf-8") as destination:
        report = {"schema": 1, "experiment": "local-graph-matrix", "complete": False,
                  "cold_means": "empty Phos compiler cache, not cold OS page cache",
                  "compiler_timing_scope": measure.COMPILER_TIMING_SCOPE,
                  "case": options.case, "lines": options.lines, "graph_size": options.graph_size,
                  "profile": options.profile, "command": options.command,
                  "repeat": options.repeat, "timeout_seconds": options.timeout, "samples": []}
        try:
            identity = measure.digest(options.phos)
            report["compiler_sha256"] = identity
            report["harness_sha256"] = measure.digest(Path(__file__).resolve())
            report["observer_sha256"] = measure.digest(Path(measure.__file__).resolve())
            report["platform"] = {"os": platform.system(), "arch": platform.machine(),
                                  "python": platform.python_version()}
            with tempfile.TemporaryDirectory(prefix="phos-graph-matrix-") as directory:
                root = Path(directory).resolve()
                stdlib = root / "empty-stdlib"
                stdlib.mkdir()
                env = measure.environment(root / "identity-cache", stdlib)
                for label, args in (("phos_version", [str(options.phos), "--version"]),
                                    ("rustc_version", ["rustc", "--version"])):
                    version = measure.observed(args, root, env, options.timeout)
                    if not measure.healthy(version) or not version["stdout"].strip():
                        raise RuntimeError(f"{label} unavailable")
                    report[label] = version["stdout"].strip()
                cases = CASES if options.case == "all" else (options.case,)
                commands = COMMANDS if options.command == "all" else (options.command,)
                profiles = ("dev", "prod") if options.profile == "both" else (options.profile,)
                complete = True
                for repetition in range(options.repeat):
                    for case in cases:
                        for profile in profiles:
                            for command in commands:
                                run = root / f"{repetition}-{case}-{profile}-{command}"
                                run.mkdir()
                                rows = run_case(options.phos, run, stdlib, case, command, profile,
                                                options.lines, options.graph_size, options.timeout)
                                for row in rows:
                                    row["repetition"] = repetition + 1
                                report["samples"].extend(rows)
                                complete &= len(rows) == len(plan(case)) and all(row["valid"] for row in rows)
                if measure.digest(options.phos) != identity:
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
