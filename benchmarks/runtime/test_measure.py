import functools
import hashlib
import operator
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from benchmarks.runtime import measure


def sample(stdout="", stderr="", **overrides):
    result = {"returncode": 0, "elapsed_ns": 100, "timeout": False,
              "output_truncated": False, "stdout": stdout, "stderr": stderr}
    result.update(overrides)
    return result


TIMING = "Timings (ms, wall): 1.0\ntiming lexing 1 0.1 0.1\n"


class RuntimeMeasurementTests(unittest.TestCase):
    def test_independent_expected_vector_and_input(self):
        values = [0, 1, 7, 128, 255, 42, 128, 3] * 8
        pairs = list(zip(values, values[1:]))
        self.assertEqual(len(pairs), 63)
        independent = [
            sum(values), sum(v ** 2 for v in values), max(values),
            len([v for v in values if v >= 128]), sum(v >> 7 for v in values),
            sum((v % 16) * 16 + v // 16 for v in values),
            sum((v * 257) // 37 for v in values),
            sum(a ^ b for a, b in zip(values, values[1:])),
            sum(v ** 3 for v in values), functools.reduce(operator.or_, values, 0),
            sum(v % 16 for v in values), sum(v * v + 19 * v for v in values),
            sum(128 <= v < 192 for v in values), sum(min(200, max(32, v)) for v in values),
            sum(v for v in values if v % 2), sum(v ** 2 for v in values if v % 32 == 0),
            sum(int(f"{v:08b}"[::-1], 2) for v in values),
            sum(v.bit_count() for v in values), sum(v * 2 ** (v % 8) for v in values),
            sum(v ^ (v // 2) for v in values),
            sum(divmod(v * 257, 37)[1] for v in values),
            sum(7 * v ** 3 + 11 * v ** 2 + 3 * v + 17 for v in values),
            sum(divmod(b * 257, a + 1)[0] for a, b in pairs),
            sum(divmod(b * 257, a + 1)[1] for a, b in pairs),
            sum(a * b for a, b in pairs), sum(b > a for a, b in pairs),
            sum(int.from_bytes(bytes((a, b)), "big") for a, b in pairs),
            sum((256 + b - a) ** 2 for a, b in pairs),
        ]
        self.assertEqual(independent, [
            4512, 796928, 255, 24, 24, 4872, 31312, 6285,
            166801104, 255, 288, 882656, 16, 5008, 2128, 262144, 7080, 152, 271888, 4656,
            1040, 1176388560, 52704, 1384, 400104, 40, 1158816, 4923943,
        ])
        self.assertEqual([name for name, _ in measure.EXPECTED], [
            "sum", "squares", "maximum", "threshold", "threshold_shift", "nibbles",
            "division", "adjacent_xor", "cubes", "bit_union", "low_bits", "weighted",
            "continuation", "clamp", "odd_sum", "sparse_mask", "reverse_bits",
            "popcount", "variable_shift", "gray_code",
            "modulo_constant", "polynomial", "divide_variable", "modulo_variable",
            "dot_product", "rising", "big_endian16", "delta_square",
        ])
        self.assertEqual(list(measure.VALUES), values)
        self.assertEqual([v for _, v in measure.EXPECTED], independent)
        self.assertEqual(measure.INPUT_SHA256, hashlib.sha256(bytes(values)).hexdigest())
        self.assertEqual(len(measure.EXPECTED), 28)
        self.assertEqual(len(set(name for name, _ in measure.EXPECTED)), 28)

    def test_fixture_hash_is_independent_and_same_source_not_rewritten(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first"
            second = Path(directory) / "second"
            golden = measure.source_digest()
            self.assertEqual(measure.fixture(first), golden)
            self.assertEqual(measure.fixture(second), golden)
            markers = {path.name: path.stat().st_mtime_ns for path in first.iterdir()}
            self.assertEqual(measure.source_digest(first), golden)
            self.assertEqual({path.name: path.stat().st_mtime_ns for path in first.iterdir()}, markers)
            main = first / "main.phos"
            main.write_bytes(main.read_bytes().replace(b"return total", b"return other", 1))
            self.assertNotEqual(measure.source_digest(first), golden)
            main.write_bytes(b"incorrect size")
            self.assertIsNone(measure.source_digest(first))

    def test_expected_output_checks_every_label_and_value(self):
        expected = measure.EXPECTED_OUTPUT
        self.assertTrue(measure.expected_program(sample(expected)))
        self.assertTrue(measure.expected_program(sample(expected.replace("\n", "\r\n"))))
        for malformed in [
            expected.replace("squares 796928", "squares 796929"),
            expected.replace("threshold_shift 24\n", "threshold 24\n"),
            expected.replace("sum 4512\n", ""),
            expected.replace("gray_code 4656", "gray_code 4657"),
            expected.replace("gray_code 4656\n", ""),
            expected.replace("variable_shift 271888\ngray_code 4656\n",
                             "gray_code 4656\nvariable_shift 271888\n"),
            expected.replace("delta_square 4923943", "delta_square 4923944"),
            expected.replace("delta_square 4923943\n", ""),
            expected.replace("big_endian16 1158816\ndelta_square 4923943\n",
                             "delta_square 4923943\nbig_endian16 1158816\n"),
            expected + "sum 4512\n", expected.replace("4512", "04512"),
        ]:
            self.assertFalse(measure.expected_program(sample(malformed)))
        for flags in [{"returncode": 1}, {"stderr": "unexpected"}, {"timeout": True}, {"output_truncated": True}]:
            self.assertFalse(measure.expected_program(sample(expected, **flags)))

    def test_build_and_program_intervals_cache_and_digest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            case = root / "case"
            case.mkdir()
            stdlib = root / "empty"
            stdlib.mkdir()
            calls = []
            marker = None

            def observed(args, cwd, env, timeout):
                nonlocal marker
                cache = Path(env["PHOS_HOME"])
                self.assertEqual(Path(env["PHOS_STDLIB"]), stdlib)
                self.assertEqual(list(stdlib.iterdir()), [])
                self.assertEqual(timeout, 60)
                current = (cwd / "main.phos").stat().st_mtime_ns
                if marker is None:
                    marker = current
                self.assertEqual(current, marker)
                if args[1:2] == ["build"]:
                    calls.append(("build", cache, cache.exists()))
                    artifact = Path(args[args.index("-o") + 1])
                    self.assertFalse(artifact.exists())
                    cache.mkdir(exist_ok=True)
                    (cache / "marker").write_text("cache")
                    artifact.write_bytes(b"test artifact")
                    return sample(stderr=TIMING, elapsed_ns=200)
                calls.append(("program", cache, cache.exists()))
                self.assertEqual(len(args), 1)
                self.assertTrue(Path(args[0]).is_file())
                return sample(measure.EXPECTED_OUTPUT, elapsed_ns=50)

            with patch.object(measure.compiler, "observed", side_effect=observed):
                rows = measure.run_case(root / "compiler", case, stdlib, "prod", 60)
            self.assertEqual([r["phase"] for r in rows], ["cold", "warm", "clean"])
            self.assertTrue(all(r["valid"] for r in rows))
            self.assertEqual([call[0] for call in calls], ["build", "program"] * 3)
            self.assertFalse(calls[0][2])
            self.assertTrue(calls[2][2])
            self.assertFalse(calls[4][2])
            self.assertEqual(calls[0][1], calls[2][1])
            self.assertNotEqual(calls[0][1], calls[4][1])
            self.assertEqual({r["source_sha256"] for r in rows}, {measure.source_digest()})
            self.assertEqual({r["artifact_sha256"] for r in rows}, {hashlib.sha256(b"test artifact").hexdigest()})
            self.assertEqual([s["median_ns"] for s in measure.summarize(rows, "compiler")], [200] * 3)
            self.assertEqual([s["median_ns"] for s in measure.summarize(rows, "program")], [50] * 3)

    def test_failed_build_missing_timing_stale_artifact_and_wrong_output_are_invalid(self):
        for failure in ["build", "timings", "artifact", "wrong_output", "mutated_source", "mutated_artifact"]:
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                case = root / "case"
                case.mkdir()
                stdlib = root / "empty"
                stdlib.mkdir()
                calls = []
                (case / "program.exe").write_bytes(b"stale")

                def observed(args, cwd, env, timeout):
                    if args[1:2] == ["build"]:
                        calls.append("build")
                        artifact = Path(args[args.index("-o") + 1])
                        self.assertFalse(artifact.exists())
                        if failure != "artifact":
                            artifact.write_bytes(b"fresh")
                        if failure == "mutated_source":
                            (cwd / "main.phos").write_bytes(b"changed")
                        return sample(stderr="" if failure == "timings" else TIMING,
                                      returncode=1 if failure == "build" else 0)
                    calls.append("program")
                    if failure == "mutated_artifact":
                        Path(args[0]).write_bytes(b"changed artifact")
                        return sample(measure.EXPECTED_OUTPUT)
                    return sample(measure.EXPECTED_OUTPUT.replace("6285", "6286"))

                with patch.object(measure.compiler, "observed", side_effect=observed):
                    rows = measure.run_case(root / "compiler", case, stdlib, "dev", 60)
                self.assertEqual(len(rows), 1)
                self.assertFalse(rows[0]["valid"])
                self.assertEqual(calls, ["build", "program"] if failure in {"wrong_output", "mutated_artifact"} else ["build"])
                for scope in ["compiler", "program"]:
                    self.assertIsNone(measure.summarize(rows, scope)[0]["median_ns"])

    def test_missing_retained_cache_is_not_a_warm_measurement(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            case = root / "case"
            case.mkdir()
            stdlib = root / "empty"
            stdlib.mkdir()

            def observed(args, cwd, env, timeout):
                if args[1:2] == ["build"]:
                    Path(args[args.index("-o") + 1]).write_bytes(b"artifact")
                    return sample(stderr=TIMING)
                return sample(measure.EXPECTED_OUTPUT)

            with patch.object(measure.compiler, "observed", side_effect=observed):
                rows = measure.run_case(root / "compiler", case, stdlib, "dev", 60)
            self.assertEqual([r["phase"] for r in rows], ["cold", "warm"])
            self.assertTrue(rows[0]["valid"])
            self.assertFalse(rows[1]["valid"])
            self.assertIsNone(rows[1]["compiler"])
            self.assertIsNone(rows[1]["program"])

    def test_report_does_not_overwrite(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "existing.json"
            path.write_text("untouched")
            with self.assertRaises(measure.argparse.ArgumentTypeError):
                measure.compiler.report_path(str(path))
            self.assertEqual(path.read_text(), "untouched")


if __name__ == "__main__":
    unittest.main()
