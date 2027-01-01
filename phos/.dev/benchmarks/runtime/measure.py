"""Measure a fixed native scalar-integer workload with a trusted local Phos compiler."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import tempfile

from benchmarks.compiler import measure as compiler

PERIOD = (0, 1, 7, 128, 255, 42, 128, 3)
VALUES = PERIOD * 8
MIXED_VALUES = (
    0, 47, 48, 57, 58, 64, 65, 90, 91, 96, 97, 97, 98, 255, 128, 127,
    49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 49, 50, 51, 52, 53, 54,
    90, 65, 65, 64, 32, 31, 0, 0, 255, 255, 128, 129, 130, 7, 7, 1,
    97, 48, 57, 88, 89, 90, 91, 122, 123, 200, 201, 15, 16, 17, 254, 13,
)
ACCESS_VALUES = tuple(
    64 + ((37 * index + 11 * (index // 7) + (index * index % 251)) % 192)
    for index in range(512)
)
EXPECTED = (
    ("sum", 4512),
    ("squares", 796928),
    ("maximum", 255),
    ("threshold", 24),
    ("threshold_shift", 24),
    ("nibbles", 4872),
    ("division", 31312),
    ("adjacent_xor", 6285),
    ("cubes", 166801104),
    ("bit_union", 255),
    ("low_bits", 288),
    ("weighted", 882656),
    ("continuation", 16),
    ("clamp", 5008),
    ("odd_sum", 2128),
    ("sparse_mask", 262144),
    ("reverse_bits", 7080),
    ("popcount", 152),
    ("variable_shift", 271888),
    ("gray_code", 4656),
    ("modulo_constant", 1040),
    ("polynomial", 1176388560),
    ("divide_variable", 52704),
    ("modulo_variable", 1384),
    ("dot_product", 400104),
    ("rising", 40),
    ("big_endian16", 1158816),
    ("delta_square", 4923943),
    ("xor_bytes", 42),
    ("equal_byte", 3),
    ("ascii_digit", 20),
    ("ascii_lower", 5288),
    ("parity", 31),
    ("transitions", 58),
    ("moving_average", 4906),
    ("local_peaks", 7),
    ("rgb_luma", 4900),
    ("big_endian24", 313568889),
    ("rolling_hash", 860842472),
    ("fnv_step", 2977811990),
    ("rotate_xor", 1082383843),
    ("smooth", 89),
    ("checksum_mod", 5032),
    ("decimal_parse", 2293560073),
    ("crc8", 137),
    ("xor_bytes_original", 0),
    ("equal_byte_original", 0),
    ("ascii_digit_original", 0),
    ("ascii_lower_original", 4512),
    ("transitions_original", 63),
    ("checksum_mod_wrap", 13991),
    ("reverse_scan", 79512),
    ("reverse_scan_order", 20269904),
    ("stride_17", 79512),
    ("stride_17_order", 20832840),
    ("stride_257", 79512),
    ("stride_257_order", 20347720),
    ("transpose_blocks", 79512),
    ("transpose_blocks_order", 20569109),
    ("gather", 79512),
    ("gather_order", 20264400),
)
EXPECTED_OUTPUT = "".join(f"{name} {value}\n" for name, value in EXPECTED)
INPUT_SHA256 = hashlib.sha256(bytes(VALUES)).hexdigest()
MIXED_SHA256 = hashlib.sha256(bytes(MIXED_VALUES)).hexdigest()
ACCESS_SHA256 = hashlib.sha256(bytes(ACCESS_VALUES)).hexdigest()
INPUTS = {
    "original": {"count": len(VALUES), "sha256": INPUT_SHA256},
    "mixed": {"count": len(MIXED_VALUES), "sha256": MIXED_SHA256},
    "access": {"count": len(ACCESS_VALUES), "sha256": ACCESS_SHA256},
}
SOURCE = """def sum_values(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value
    return total

def squares(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value * value
    return total

def maximum(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value > total:
            total = value
    return total

def threshold(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value >= 128:
            total += 1
    return total

def threshold_shift(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value >> 7
    return total

def nibbles(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += ((value & 15) << 4) | (value >> 4)
    return total

def division(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += (value * 257) // 37
    return total

def adjacent_xor(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            total += value ^ previous
        previous = value
    return total

def cubes(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value * value * value
    return total

def bit_union(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = total | value
    return total

def low_bits(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value & 15
    return total

def weighted(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value * (value + 19)
    return total

def continuation(values List[Int]) -> Int:
    total := 0
    for value in values:
        if (value & 192) == 128:
            total += 1
    return total

def clamp(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value > 200:
            total += 200
        elseif value < 32:
            total += 32
        else:
            total += value
    return total

def odd_sum(values List[Int]) -> Int:
    total := 0
    for value in values:
        if (value & 1) == 1:
            total += value
    return total

def sparse_mask(values List[Int]) -> Int:
    total := 0
    for value in values:
        if (value & 31) == 0:
            total += value * value
    return total

def reverse_bits(values List[Int]) -> Int:
    total := 0
    for value in values:
        swapped := ((value >> 1) & 85) | ((value & 85) << 1)
        swapped = ((swapped >> 2) & 51) | ((swapped & 51) << 2)
        total += ((swapped & 15) << 4) | (swapped >> 4)
    return total

def popcount(values List[Int]) -> Int:
    total := 0
    for value in values:
        packed := value - ((value >> 1) & 85)
        packed = (packed & 51) + ((packed >> 2) & 51)
        total += (packed + (packed >> 4)) & 15
    return total

def variable_shift(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value << (value & 7)
    return total

def gray_code(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += value ^ (value >> 1)
    return total

def modulo_constant(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += (value * 257) % 37
    return total

def polynomial(values List[Int]) -> Int:
    total := 0
    for value in values:
        total += ((value * 7 + 11) * value + 3) * value + 17
    return total

def divide_variable(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            total += (value * 257) // (previous + 1)
        previous = value
    return total

def modulo_variable(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            total += (value * 257) % (previous + 1)
        previous = value
    return total

def dot_product(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            total += value * previous
        previous = value
    return total

def rising(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            if value > previous:
                total += 1
        previous = value
    return total

def big_endian16(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            total += (previous << 8) | value
        previous = value
    return total

def delta_square(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            distance := value + 256 - previous
            total += distance * distance
        previous = value
    return total

def xor_bytes(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = total ^ value
    return total

def equal_byte(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value == 97:
            total += 1
    return total

def ascii_digit(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value >= 48 and value <= 57:
            total += 1
    return total

def ascii_lower(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value >= 65 and value <= 90:
            total += value + 32
        else:
            total += value
    return total

def parity(values List[Int]) -> Int:
    total := 0
    for value in values:
        folded := value ^ (value >> 4)
        folded = folded ^ (folded >> 2)
        folded = folded ^ (folded >> 1)
        total += folded & 1
    return total

def transitions(values List[Int]) -> Int:
    total := 0
    previous := 0
    first := true
    for value in values:
        if first:
            first = false
        else:
            if value != previous:
                total += 1
        previous = value
    return total

def moving_average(values List[Int]) -> Int:
    total := 0
    seen := 0
    older := 0
    previous := 0
    for value in values:
        if seen >= 2:
            total += (older + previous + value) // 3
        older = previous
        previous = value
        seen += 1
    return total

def local_peaks(values List[Int]) -> Int:
    total := 0
    seen := 0
    older := 0
    previous := 0
    for value in values:
        if seen >= 2:
            if previous > older and previous > value:
                total += 1
        older = previous
        previous = value
        seen += 1
    return total

def rgb_luma(values List[Int]) -> Int:
    total := 0
    seen := 0
    older := 0
    previous := 0
    for value in values:
        if seen >= 2:
            total += (77 * older + 150 * previous + 29 * value) >> 8
        older = previous
        previous = value
        seen += 1
    return total

def big_endian24(values List[Int]) -> Int:
    total := 0
    seen := 0
    older := 0
    previous := 0
    for value in values:
        if seen >= 2:
            total += (older << 16) | (previous << 8) | value
        older = previous
        previous = value
        seen += 1
    return total

def rolling_hash(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = (total * 33 + value) & 4294967295
    return total

def fnv_step(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = ((total ^ value) * 16777619) & 4294967295
    return total

def rotate_xor(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = (((total << 5) | (total >> 27)) & 4294967295) ^ value
    return total

def smooth(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = (7 * total + value) // 8
    return total

def checksum_mod(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = (total + value) % 65521
    return total

def decimal_parse(values List[Int]) -> Int:
    total := 0
    for value in values:
        if value >= 48 and value <= 57:
            total = (total * 10 + value - 48) & 4294967295
    return total

def crc8(values List[Int]) -> Int:
    total := 0
    for value in values:
        total = total ^ value
        for _round in 0..8:
            if (total & 128) != 0:
                total = ((total << 1) ^ 7) & 255
            else:
                total = (total << 1) & 255
    return total

def reverse_scan(values List[Int], ordered Bool) -> Int:
    size := len(values)
    if size != 512:
        return -1
    total := 0
    for index in 0..size:
        position := size - 1 - index
        if position in 0..len(values):
            value := values[position]
            if ordered:
                total += (index + 1) * value
            else:
                total += value
        else:
            return -1
    return total

def stride_17(values List[Int], ordered Bool) -> Int:
    size := len(values)
    if size != 512:
        return -1
    total := 0
    for index in 0..size:
        position := (index * 17) & (size - 1)
        if position in 0..len(values):
            value := values[position]
            if ordered:
                total += (index + 1) * value
            else:
                total += value
        else:
            return -1
    return total

def stride_257(values List[Int], ordered Bool) -> Int:
    size := len(values)
    if size != 512:
        return -1
    total := 0
    for index in 0..size:
        position := (index * 257) & (size - 1)
        if position in 0..len(values):
            value := values[position]
            if ordered:
                total += (index + 1) * value
            else:
                total += value
        else:
            return -1
    return total

def transpose_blocks(values List[Int], ordered Bool) -> Int:
    size := len(values)
    if size != 512:
        return -1
    total := 0
    for index in 0..size:
        position := ((index & 63) * (size // 64)) + (index // 64)
        if position in 0..len(values):
            value := values[position]
            if ordered:
                total += (index + 1) * value
            else:
                total += value
        else:
            return -1
    return total

def gather(values List[Int], ordered Bool) -> Int:
    size := len(values)
    if size != 512:
        return -1
    total := 0
    for index in 0..size:
        position := (index * 1103515245 + 12345) & (size - 1)
        if position in 0..len(values):
            value := values[position]
            if ordered:
                total += (index + 1) * value
            else:
                total += value
        else:
            return -1
    return total

def main():
    values List[Int] := [""" + ", ".join(map(str, VALUES)) + """]
    print("sum", sum_values(values))
    print("squares", squares(values))
    print("maximum", maximum(values))
    print("threshold", threshold(values))
    print("threshold_shift", threshold_shift(values))
    print("nibbles", nibbles(values))
    print("division", division(values))
    print("adjacent_xor", adjacent_xor(values))
    print("cubes", cubes(values))
    print("bit_union", bit_union(values))
    print("low_bits", low_bits(values))
    print("weighted", weighted(values))
    print("continuation", continuation(values))
    print("clamp", clamp(values))
    print("odd_sum", odd_sum(values))
    print("sparse_mask", sparse_mask(values))
    print("reverse_bits", reverse_bits(values))
    print("popcount", popcount(values))
    print("variable_shift", variable_shift(values))
    print("gray_code", gray_code(values))
    print("modulo_constant", modulo_constant(values))
    print("polynomial", polynomial(values))
    print("divide_variable", divide_variable(values))
    print("modulo_variable", modulo_variable(values))
    print("dot_product", dot_product(values))
    print("rising", rising(values))
    print("big_endian16", big_endian16(values))
    print("delta_square", delta_square(values))
    mixed List[Int] := [""" + ", ".join(map(str, MIXED_VALUES)) + """]
    print("xor_bytes", xor_bytes(mixed))
    print("equal_byte", equal_byte(mixed))
    print("ascii_digit", ascii_digit(mixed))
    print("ascii_lower", ascii_lower(mixed))
    print("parity", parity(mixed))
    print("transitions", transitions(mixed))
    print("moving_average", moving_average(mixed))
    print("local_peaks", local_peaks(mixed))
    print("rgb_luma", rgb_luma(mixed))
    print("big_endian24", big_endian24(mixed))
    print("rolling_hash", rolling_hash(mixed))
    print("fnv_step", fnv_step(mixed))
    print("rotate_xor", rotate_xor(mixed))
    print("smooth", smooth(mixed))
    print("checksum_mod", checksum_mod(mixed))
    print("decimal_parse", decimal_parse(mixed))
    print("crc8", crc8(mixed))
    print("xor_bytes_original", xor_bytes(values))
    print("equal_byte_original", equal_byte(values))
    print("ascii_digit_original", ascii_digit(values))
    print("ascii_lower_original", ascii_lower(values))
    print("transitions_original", transitions(values))
    access List[Int] := [""" + ", ".join(map(str, ACCESS_VALUES)) + """]
    print("checksum_mod_wrap", checksum_mod(access))
    print("reverse_scan", reverse_scan(access, false))
    print("reverse_scan_order", reverse_scan(access, true))
    print("stride_17", stride_17(access, false))
    print("stride_17_order", stride_17(access, true))
    print("stride_257", stride_257(access, false))
    print("stride_257_order", stride_257(access, true))
    print("transpose_blocks", transpose_blocks(access, false))
    print("transpose_blocks_order", transpose_blocks(access, true))
    print("gather", gather(access, false))
    print("gather_order", gather(access, true))
"""
FILES = {"main.phos": SOURCE.encode("utf-8"),
         "phos.toml": b'name = "runtime_measurement"\n'}


def source_digest(project=None):
    joined = hashlib.sha256()
    for name, content in sorted(FILES.items()):
        if project is not None:
            path = project / name
            if path.is_symlink() or not path.is_file() or path.stat().st_size != len(content):
                return None
            with path.open("rb") as source:
                observed = source.read(len(content) + 1)
            if len(observed) != len(content):
                return None
            content = observed
        joined.update(name.encode("ascii") + b"\0" + content + b"\0")
    return joined.hexdigest()


def fixture(project):
    project.mkdir()
    for name, content in FILES.items():
        with (project / name).open("xb") as output:
            output.write(content)
    return source_digest(project)


def expected_program(sample):
    return compiler.expected_program(sample, EXPECTED_OUTPUT) and sample["stderr"] == ""


def environment(home, stdlib):
    env = compiler.environment(home, stdlib)
    # A caller's cache TTL could discard the retained warm artifacts.
    env.pop("PHOS_CACHE_TTL", None)
    return env


def empty_stdlib(path):
    return path.is_dir() and not path.is_symlink() and not any(path.iterdir())


def run_case(binary, root, stdlib, profile, timeout):
    project = root / "project"
    artifact = root / "program.exe"
    baseline = fixture(project)
    if baseline != source_digest():
        raise RuntimeError("initial fixture hash mismatch")
    mtimes = {name: (project / name).stat().st_mtime_ns for name in FILES}

    def unchanged():
        return (source_digest(project) == baseline and
                all((project / name).stat().st_mtime_ns == marker
                    for name, marker in mtimes.items()))

    rows = []
    for phase, cache in [("cold", "base"), ("warm", "base"), ("clean", "clean")]:
        home = root / cache
        if phase == "warm":
            cache_ok = home.is_dir() and not home.is_symlink() and any(home.iterdir())
        else:
            cache_ok = not home.exists() and not home.is_symlink()
        row = {"profile": profile, "phase": phase, "source_sha256": baseline,
               "input_sha256": INPUT_SHA256, "inputs": INPUTS, "artifact_sha256": None,
               "compiler": None, "compiler_timings": None, "program": None,
               "valid": False}
        if (not cache_ok or not empty_stdlib(stdlib)
                or not unchanged()):
            row["error"] = "fixture or cache state not as requested"
            rows.append(row)
            break
        if artifact.exists() or artifact.is_symlink():
            artifact.unlink()
        env = environment(home, stdlib)
        built = compiler.observed(
            [str(binary), "build", "main.phos", "-p", profile, "--timings", "-o", str(artifact)],
            project, env, timeout,
        )
        parsed = compiler.timings(built["stderr"])
        run = None
        artifact_sha256 = None
        if (compiler.healthy(built) and parsed is not None
                and unchanged() and empty_stdlib(stdlib)
                and artifact.is_file() and not artifact.is_symlink()):
            artifact_sha256 = compiler.digest(artifact)
            # Measure the actual native executable separately from compilation.
            run = compiler.observed([str(artifact)], project, env, timeout)
        valid = (run is not None and expected_program(run)
                 and unchanged() and empty_stdlib(stdlib)
                 and artifact.is_file() and not artifact.is_symlink()
                 and compiler.digest(artifact) == artifact_sha256)
        row.update(artifact_sha256=artifact_sha256, compiler=built,
                   compiler_timings=parsed, program=run, valid=bool(valid))
        rows.append(row)
        if not valid:
            break
    return rows


def summarize(rows, scope):
    return compiler.summarize([
        {"command": scope, "profile": row["profile"], "phase": row["phase"],
         "elapsed_ns": row[scope]["elapsed_ns"] if row[scope] is not None else None,
         "valid": row["valid"]}
        for row in rows
    ])


def scrub(sample, root, binary):
    if sample is None:
        return
    replacements = [(str(root), "<fixture>"), (str(binary), "<compiler>")]
    home = str(Path.home())
    if home and home != "/":
        replacements.append((home, "<home>"))
    for channel in ("stdout", "stderr"):
        for path, replacement in replacements:
            sample[channel] = sample[channel].replace(path, replacement)


def arguments(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phos", required=True, type=compiler.absolute_file)
    parser.add_argument("--report", required=True, type=compiler.report_path)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 6))
    parser.add_argument("--timeout", type=int, default=60, choices=range(1, 121))
    parser.add_argument("--profile", choices=["dev", "prod", "both"], default="both")
    return parser.parse_args(argv)


def main(argv=None):
    options = arguments(argv)
    with options.report.open("x", encoding="utf-8") as destination:
        report = {
            "schema": 1,
            "workload": "scalar-list-int-fifty-formulas-three-inputs",
            "input_count": len(VALUES), "input_sha256": INPUT_SHA256, "inputs": INPUTS,
            "fixture_sha256": source_digest(), "expected_results": list(EXPECTED),
            "cold_means": "empty Phos cache, not cold OS page cache",
            "compiler_timing_scope": compiler.COMPILER_TIMING_SCOPE,
            "program_timing_scope": "direct process wall time including startup, all fifty formulas, six contrast cases, five order witnesses and output",
            "samples": [], "complete": False,
        }
        try:
            report["compiler_sha256"] = compiler.digest(options.phos)
            report["harness_sha256"] = compiler.digest(Path(__file__).resolve())
            report["compiler_helper_sha256"] = compiler.digest(Path(compiler.__file__).resolve())
            report["platform"] = {"os": platform.system(), "arch": platform.machine(),
                                  "python": platform.python_version()}
            with tempfile.TemporaryDirectory(prefix="phos-runtime-measure-") as work:
                root = Path(work).resolve()
                stdlib = root / "empty-stdlib"
                stdlib.mkdir()
                env = environment(root / "identity-cache", stdlib)
                for label, command in [("phos_version", [str(options.phos), "--version"]),
                                       ("rustc_version", ["rustc", "--version"])]:
                    result = compiler.observed(command, root, env, options.timeout)
                    if not compiler.healthy(result) or not result["stdout"].strip():
                        raise RuntimeError(f"{label} unavailable")
                    scrub(result, root, options.phos)
                    report[label] = result["stdout"].strip()
                if compiler.digest(options.phos) != report["compiler_sha256"]:
                    raise RuntimeError("compiler changed during observation")
                profiles = ["dev", "prod"] if options.profile == "both" else [options.profile]
                complete = True
                for repetition in range(options.repeat):
                    for profile in profiles:
                        case = root / f"{repetition}-{profile}"
                        case.mkdir()
                        rows = run_case(options.phos, case, stdlib, profile, options.timeout)
                        for row in rows:
                            row["repetition"] = repetition + 1
                            scrub(row["compiler"], root, options.phos)
                            scrub(row["program"], root, options.phos)
                        report["samples"].extend(rows)
                        complete &= len(rows) == 3 and all(row["valid"] for row in rows)
                if compiler.digest(options.phos) != report["compiler_sha256"]:
                    # No sample may be presented as valid if compiler identity changed.
                    for row in report["samples"]:
                        row["valid"] = False
                    raise RuntimeError("compiler changed during measurement")
                report["complete"] = complete
        except (OSError, RuntimeError) as error:
            # Incomplete unexpected observation is not a trusted summary.
            for row in report["samples"]:
                row["valid"] = False
            report["error"] = type(error).__name__
        report["compiler_summary"] = summarize(report["samples"], "compiler")
        report["program_summary"] = summarize(report["samples"], "program")
        json.dump(report, destination, indent=2, ensure_ascii=False)
        destination.write("\n")
    return 0 if report["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
