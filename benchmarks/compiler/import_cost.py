"""Opt-in warm check/emit timings for fixed, trusted local import variants."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import statistics
import tempfile

from benchmarks.compiler import measure

VARIANTS = ("baseline", "unused_one", "unused_three", "used_one")
COMMANDS = ("check", "emit")
MODULE_COUNTS = dict(zip(VARIANTS, (1, 2, 4, 2)))
EXPECTED = "7\n"
CHECK_OK = re.compile(
    r"OK \[import_cost\] \(main\.phos\) \| module: (\d+)/(\d+) neu"
    r" \| rustc: \d+ ms \| cache: \d+(?:\.\d+)? (?:B|KB|MB)\n"
)


def sources(variant):
    if variant not in VARIANTS:
        raise ValueError("unknown fixture variant")
    local = "def value() -> Int:\n    return 7\n\ndef main():\n    print(value())\n"
    entry = {
        "baseline": local,
        "unused_one": "import .alpha\n" + local,
        "unused_three": "import .alpha\nimport .beta\nimport .gamma\n" + local,
        "used_one": "from .alpha import value\ndef main():\n    print(value())\n",
    }[variant]
    # All four projects contain the same auxiliary files; only the entry changes.
    return {
        "phos.toml": 'name = "import_cost"\n',
        "main.phos": entry,
        "alpha.phos": "def value() -> Int:\n    return 7\n",
        "beta.phos": "def double_value() -> Int:\n    return 14\n",
        "gamma.phos": "def triple_value() -> Int:\n    return 21\n",
    }


def fixture(project, variant):
    project.mkdir()
    for name, content in sources(variant).items():
        (project / name).write_bytes(content.encode("utf-8"))
    return snapshot(project, variant)


def snapshot(project, variant):
    expected = sources(variant)
    if {p.name for p in project.iterdir()} != expected.keys():
        return None
    combined = hashlib.sha256()
    mtimes = {}
    for name, content in sorted(expected.items()):
        raw = content.encode("utf-8")
        path = project / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size != len(raw):
            return None
        with path.open("rb") as stream:
            if stream.read(len(raw) + 1) != raw:
                return None
        mtimes[name] = path.stat().st_mtime_ns
        combined.update(name.encode("ascii") + b"\0" + raw + b"\0")
    return combined.hexdigest(), mtimes


def clean(sample):
    # The shared observer decodes with replacement. Reject replacement
    # characters rather than accepting a lossy comparison or byte count.
    return (measure.healthy(sample) and sample["stderr"] == ""
            and "\ufffd" not in sample["stdout"])


def valid_check(sample, variant):
    match = CHECK_OK.fullmatch(sample["stdout"].replace("\r\n", "\n"))
    return (clean(sample) and match is not None
            and int(match[2]) == MODULE_COUNTS[variant]
            and int(match[1]) <= int(match[2]))


def valid_emit(sample, reference):
    return (clean(sample) and "fn main() {" in sample["stdout"]
            and (reference is None or sample["stdout"] == reference))


def valid_program(sample):
    return clean(sample) and sample["stdout"].replace("\r\n", "\n") == EXPECTED


def digest_text(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def output_info(sample, valid):
    # No raw generated code or incidental absolute paths in reports.
    # Counts are exact UTF-8 bytes only for non-truncated, valid decoding.
    exact = (not sample["output_truncated"]
             and all("\ufffd" not in sample[key] for key in ("stdout", "stderr")))
    return {
        "valid": bool(valid), "returncode": sample["returncode"],
        "timeout": sample["timeout"], "output_truncated": sample["output_truncated"],
        "stdout_bytes": len(sample["stdout"].encode("utf-8")) if exact else None,
        "stderr_bytes": len(sample["stderr"].encode("utf-8")) if exact else None,
        "stdout_sha256": digest_text(sample["stdout"]) if exact else None,
    }


def invoke(binary, root, stdlib, profile, command, home, timeout, extra=()):
    args = [str(binary), command, "main.phos", "-p", profile, *extra]
    return measure.observed(args, root / "project", measure.environment(root / home, stdlib), timeout)


def prepare(binary, root, stdlib, profile, variant, timeout):
    """Independent untimed semantic build/run and clean emitted-source reference."""
    root.mkdir()
    project = root / "project"
    identity = fixture(project, variant)
    record = {"profile": profile, "variant": variant, "source_sha256": identity[0],
              "expected_stdout": EXPECTED, "modules": MODULE_COUNTS[variant], "valid": False}
    artifact = root / "program.exe"
    build = invoke(binary, root, stdlib, profile, "build", "semantic-cache", timeout,
                   ("-o", str(artifact)))
    built = clean(build) and artifact.is_file() and not artifact.is_symlink()
    record["build"] = output_info(build, built)
    if not built or snapshot(project, variant) != identity:
        return record, identity, None
    artifact_digest = measure.digest(artifact)
    run = measure.observed([str(artifact)], project,
                           measure.environment(root / "semantic-cache", stdlib), timeout)
    ran = (valid_program(run) and snapshot(project, variant) == identity
           and artifact.is_file() and not artifact.is_symlink()
           and measure.digest(artifact) == artifact_digest)
    record["program"] = output_info(run, ran)
    record["artifact_sha256"] = artifact_digest
    if not ran:
        return record, identity, None
    emit = invoke(binary, root, stdlib, profile, "emit", "reference-cache", timeout)
    emitted = valid_emit(emit, None) and snapshot(project, variant) == identity
    record["emit_reference"] = output_info(emit, emitted)
    record["valid"] = bool(emitted)
    return record, identity, emit["stdout"] if emitted else None


def measure_one(binary, root, stdlib, profile, variant, command, identity, reference,
                timeout, repetition=None):
    """Each command retains its own isolated cache; warmups are not timed samples."""
    project = root / "project"
    if snapshot(project, variant) != identity:
        sample = {"returncode": None, "timeout": False, "output_truncated": False,
                  "stdout": "", "stderr": "", "elapsed_ns": None}
        valid = False
    else:
        sample = invoke(binary, root, stdlib, profile, command, f"{command}-cache", timeout)
        checked = valid_check(sample, variant) if command == "check" else valid_emit(sample, reference)
        valid = (checked and snapshot(project, variant) == identity
                 and type(sample["elapsed_ns"]) is int and sample["elapsed_ns"] > 0)
    row = {"profile": profile, "variant": variant, "command": command,
           "source_sha256": identity[0], **output_info(sample, valid)}
    if repetition is not None:
        row.update(repetition=repetition, elapsed_ns=sample["elapsed_ns"])
    return row


def rotated(offset):
    offset %= len(VARIANTS)
    return VARIANTS[offset:] + VARIANTS[:offset]


def run_profile(binary, root, stdlib, profile, repeat, timeout):
    validations, warmups, samples = [], [], []
    fixtures = {}
    for variant in VARIANTS:
        case = root / f"{profile}-{variant}"
        record, identity, reference = prepare(binary, case, stdlib, profile, variant, timeout)
        validations.append(record)
        fixtures[variant] = (case, identity, reference)
    if not all(row["valid"] for row in validations):
        return validations, warmups, samples, False
    for command in COMMANDS:
        for variant in VARIANTS:
            case, identity, reference = fixtures[variant]
            warmups.append(measure_one(binary, case, stdlib, profile, variant, command,
                                       identity, reference, timeout))
    if not all(row["valid"] for row in warmups):
        return validations, warmups, samples, False
    for repetition in range(repeat):
        for offset, command in enumerate(COMMANDS):
            for variant in rotated(repetition + offset):
                case, identity, reference = fixtures[variant]
                row = measure_one(binary, case, stdlib, profile, variant, command,
                                  identity, reference, timeout, repetition + 1)
                samples.append(row)
                if not row["valid"]:
                    return validations, warmups, samples, False
    return validations, warmups, samples, True


def summarize(rows):
    grouped = {}
    for row in rows:
        grouped.setdefault((row["profile"], row["command"], row["variant"]), []).append(row)
    result = []
    for (profile, command, variant), samples in sorted(grouped.items()):
        values = [row["elapsed_ns"] for row in samples if row["valid"]]
        result.append({"profile": profile, "command": command, "variant": variant,
                       "valid_samples": len(values), "invalid_samples": len(samples) - len(values),
                       "median_ns": statistics.median(values) if values else None,
                       "min_ns": min(values) if values else None,
                       "max_ns": max(values) if values else None})
    return result


def arguments(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phos", required=True, type=measure.absolute_file)
    parser.add_argument("--report", required=True, type=measure.report_path)
    parser.add_argument("--profile", choices=("dev", "prod", "both"), default="both")
    parser.add_argument("--repeat", type=int, choices=range(1, 6), default=1)
    parser.add_argument("--timeout", type=int, choices=range(1, 121), default=60)
    options = parser.parse_args(argv)
    if options.report.parent.resolve().is_relative_to(Path(__file__).resolve().parents[2]):
        parser.error("report must be outside the checkout")
    return options


def main(argv=None):
    options = arguments(argv)
    with options.report.open("x", encoding="utf-8") as destination:
        report = {"schema": 1, "experiment": "local-import-cost", "complete": False,
                  "compiler_timing_scope": "direct process wall time without --timings",
                  "repeat": options.repeat, "profile": options.profile,
                  "timeout_seconds": options.timeout, "validations": [], "warmups": [], "samples": []}
        try:
            identity = measure.digest(options.phos)
            report["compiler_sha256"] = identity
            report["harness_sha256"] = measure.digest(Path(__file__).resolve())
            report["observer_sha256"] = measure.digest(Path(measure.__file__).resolve())
            report["platform"] = {"os": platform.system(), "arch": platform.machine(),
                                  "python": platform.python_version()}
            with tempfile.TemporaryDirectory(prefix="phos-local-import-cost-") as temporary:
                root = Path(temporary).resolve()
                stdlib = root / "empty-stdlib"
                stdlib.mkdir()
                env = measure.environment(root / "identity-cache", stdlib)
                for label, args in (("phos_version", [str(options.phos), "--version"]),
                                    ("rustc_version", ["rustc", "--version"])):
                    version = measure.observed(args, root, env, options.timeout)
                    if not clean(version) or not version["stdout"].strip():
                        raise RuntimeError(f"{label} unavailable")
                    report[label] = version["stdout"].strip()
                profiles = ("dev", "prod") if options.profile == "both" else (options.profile,)
                complete = True
                for profile in profiles:
                    validations, warmups, samples, valid = run_profile(
                        options.phos, root, stdlib, profile, options.repeat, options.timeout)
                    report["validations"].extend(validations)
                    report["warmups"].extend(warmups)
                    report["samples"].extend(samples)
                    complete &= valid
                if measure.digest(options.phos) != identity:
                    raise RuntimeError("compiler identity changed")
                report["complete"] = complete
        except (OSError, RuntimeError) as error:
            report["error"] = type(error).__name__
            # An interrupted or changed compiler identity invalidates any
            # previously retained timings in this report.
            for row in report["samples"]:
                row["valid"] = False
        report["summary"] = summarize(report["samples"])
        json.dump(report, destination, indent=2, ensure_ascii=False)
        destination.write("\n")
    return 0 if report["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
