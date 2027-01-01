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
        mixed = [
            0, 47, 48, 57, 58, 64, 65, 90, 91, 96, 97, 97, 98, 255, 128, 127,
            49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 49, 50, 51, 52, 53, 54,
            90, 65, 65, 64, 32, 31, 0, 0, 255, 255, 128, 129, 130, 7, 7, 1,
            97, 48, 57, 88, 89, 90, 91, 122, 123, 200, 201, 15, 16, 17, 254, 13,
        ]
        mixed_pairs = list(zip(mixed, mixed[1:]))
        triples = list(zip(mixed, mixed[1:], mixed[2:]))
        self.assertEqual((len(mixed_pairs), len(triples)), (63, 62))

        def contrasts(sequence):
            return [
                functools.reduce(operator.xor, sequence, 0),
                sequence.count(97),
                sum(48 <= v <= 57 for v in sequence),
                sum(v + 32 if 65 <= v <= 90 else v for v in sequence),
                sum(x != y for x, y in zip(sequence, sequence[1:])),
            ]

        def rotate(state, byte):
            high, low = divmod(state, 2 ** 27)
            return (low * 32 + high) ^ byte

        def crc_remainder(state, byte):
            polynomial = (state ^ byte) * 256
            for degree in range(15, 7, -1):
                if polynomial // (2 ** degree) % 2:
                    polynomial ^= 0x107 * 2 ** (degree - 8)
            return polynomial

        xor_bytes, equal_byte, ascii_digit, ascii_lower, transitions = contrasts(mixed)
        digits = "".join(str(v - 48) for v in mixed if 48 <= v <= 57)
        self.assertEqual(digits, "09123456789012345609")
        independent.extend([
            xor_bytes, equal_byte, ascii_digit, ascii_lower,
            sum(v.bit_count() % 2 for v in mixed), transitions,
            sum((a + b + c) // 3 for a, b, c in triples),
            sum(b > max(a, c) for a, b, c in triples),
            sum((77 * a + 150 * b + 29 * c) // 256 for a, b, c in triples),
            sum(int.from_bytes(bytes((a, b, c)), "big") for a, b, c in triples),
            functools.reduce(lambda cur, byte: (33 * cur + byte) % 2 ** 32, mixed, 0),
            functools.reduce(lambda cur, byte: ((cur ^ byte) * 16777619) % 2 ** 32, mixed, 0),
            functools.reduce(rotate, mixed, 0),
            functools.reduce(lambda cur, byte: (7 * cur + byte) // 8, mixed, 0),
            sum(mixed) % 65521,
            int(digits) % 2 ** 32,
            functools.reduce(crc_remainder, mixed, 0),
        ])
        independent.extend(contrasts(values))
        # Fixed larger input, independently express each traversal as a
        # permutation. A correct sum alone cannot distinguish the order.
        access = [64 + (37 * i + 11 * divmod(i, 7)[0] + divmod(i ** 2, 251)[1]) % 192
                  for i in range(512)]
        self.assertEqual(access[:16], [64, 102, 142, 184, 228, 82, 130, 191,
                                       243, 105, 161, 219, 87, 149, 224, 98])
        self.assertEqual(access[-8:], [116, 158, 202, 248, 104, 154, 206, 79])
        schedules = [
            list(reversed(range(512))),
            [(17 * i) % 512 for i in range(512)],
            [(257 * i) % 512 for i in range(512)],
            [row * 8 + column for column in range(8) for row in range(64)],
            [(1103515245 * i + 12345) % 512 for i in range(512)],
        ]
        starts = [[511, 510, 509, 508, 507, 506, 505, 504],
                  [0, 17, 34, 51, 68, 85, 102, 119],
                  [0, 257, 2, 259, 4, 261, 6, 263],
                  [0, 8, 16, 24, 32, 40, 48, 56],
                  [57, 166, 275, 384, 493, 90, 199, 308]]
        ends = [[3, 2, 1, 0], [444, 461, 478, 495], [508, 253, 510, 255],
                [487, 495, 503, 511], [133, 242, 351, 460]]
        independent.append(sum(access) % 65521)
        witnesses = []
        sequential = sum((i + 1) * v for i, v in enumerate(access))
        self.assertEqual(sequential, 20519752)
        for schedule, first, last in zip(schedules, starts, ends):
            self.assertEqual(sorted(schedule), list(range(512)))
            self.assertEqual(schedule[:8], first)
            self.assertEqual(schedule[-4:], last)
            ordered = [access[position] for position in schedule]
            witness = sum((i + 1) * v for i, v in enumerate(ordered))
            independent.extend([sum(ordered), witness])
            witnesses.append(witness)
        self.assertEqual(len(set(witnesses + [sequential])), 6)
        self.assertEqual(independent, [
            4512, 796928, 255, 24, 24, 4872, 31312, 6285,
            166801104, 255, 288, 882656, 16, 5008, 2128, 262144, 7080, 152, 271888, 4656,
            1040, 1176388560, 52704, 1384, 400104, 40, 1158816, 4923943,
            42, 3, 20, 5288, 31, 58, 4906, 7, 4900, 313568889,
            860842472, 2977811990, 1082383843, 89, 5032, 2293560073, 137,
            0, 0, 0, 4512, 63,
            13991, 79512, 20269904, 79512, 20832840, 79512, 20347720,
            79512, 20569109, 79512, 20264400,
        ])
        self.assertEqual([name for name, _ in measure.EXPECTED], [
            "sum", "squares", "maximum", "threshold", "threshold_shift", "nibbles",
            "division", "adjacent_xor", "cubes", "bit_union", "low_bits", "weighted",
            "continuation", "clamp", "odd_sum", "sparse_mask", "reverse_bits",
            "popcount", "variable_shift", "gray_code",
            "modulo_constant", "polynomial", "divide_variable", "modulo_variable",
            "dot_product", "rising", "big_endian16", "delta_square",
            "xor_bytes", "equal_byte", "ascii_digit", "ascii_lower", "parity", "transitions",
            "moving_average", "local_peaks", "rgb_luma", "big_endian24", "rolling_hash",
            "fnv_step", "rotate_xor", "smooth", "checksum_mod", "decimal_parse", "crc8",
            "xor_bytes_original", "equal_byte_original", "ascii_digit_original",
            "ascii_lower_original", "transitions_original",
            "checksum_mod_wrap", "reverse_scan", "reverse_scan_order",
            "stride_17", "stride_17_order", "stride_257", "stride_257_order",
            "transpose_blocks", "transpose_blocks_order", "gather", "gather_order",
        ])
        self.assertEqual(list(measure.VALUES), values)
        self.assertEqual([v for _, v in measure.EXPECTED], independent)
        self.assertEqual(measure.INPUT_SHA256, hashlib.sha256(bytes(values)).hexdigest())
        self.assertEqual(list(measure.MIXED_VALUES), mixed)
        self.assertEqual(measure.INPUTS, {
            "original": {"count": 64, "sha256": hashlib.sha256(bytes(values)).hexdigest()},
            "mixed": {"count": 64, "sha256": hashlib.sha256(bytes(mixed)).hexdigest()},
            "access": {"count": 512, "sha256": hashlib.sha256(bytes(access)).hexdigest()},
        })
        self.assertEqual(measure.MIXED_SHA256,
                         "223c41439b8b9917f95581256fed1dd1c995209bd634fa63c9b52ca9abb76127")
        self.assertEqual(list(measure.ACCESS_VALUES), access)
        self.assertEqual(measure.ACCESS_SHA256,
                         "65442b8adaef61936259a7f3e471a19206c1eabbb2106b41b653e01e3589441a")
        self.assertEqual(len(measure.EXPECTED), 61)
        self.assertEqual(len(set(name for name, _ in measure.EXPECTED)), 61)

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
            expected.replace("crc8 137", "crc8 138"),
            expected.replace("transitions_original 63\n", ""),
            expected.replace("ascii_lower_original 4512\ntransitions_original 63\n",
                             "transitions_original 63\nascii_lower_original 4512\n"),
            expected.replace("gather_order 20264400", "gather_order 20519752"),
            expected.replace("gather_order 20264400\n", ""),
            expected.replace("gather 79512\ngather_order 20264400\n",
                             "gather_order 20264400\ngather 79512\n"),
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
            self.assertTrue(all(r["inputs"] == measure.INPUTS for r in rows))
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
