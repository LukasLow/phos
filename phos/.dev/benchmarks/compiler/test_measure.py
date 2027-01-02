import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

from benchmarks.compiler import graph_matrix, import_cost, measure


class MeasurementTests(unittest.TestCase):
    def test_fixture_hash_and_expected_change(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            base = measure.fixture(root)
            markers = {path.name: path.stat().st_mtime_ns for path in root.iterdir()}
            self.assertEqual(measure.fixture(root), base)
            self.assertEqual({path.name: path.stat().st_mtime_ns for path in root.iterdir()}, markers)
            new = measure.fixture(root, True)
            self.assertEqual((root / "main.phos").stat().st_mtime_ns, markers["main.phos"])
            self.assertEqual((root / "middle.phos").stat().st_mtime_ns, markers["middle.phos"])
            self.assertNotEqual(base[0], new[0])
            self.assertEqual((base[1], new[1]), ("7\n", "8\n"))

    def test_source_snapshot_and_check_validation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            measure.fixture(root)
            original = measure.source_snapshot(root)
            self.assertIsNotNone(original)
            self.assertEqual(measure.source_snapshot(root), original)
            (root / "unexpected.phos").write_text("def extra():\n    print(1)\n")
            self.assertIsNone(measure.source_snapshot(root))
            (root / "unexpected.phos").unlink()
            (root / "helper.phos").write_text("changed\n")
            self.assertIsNone(measure.source_snapshot(root))
        good = {"returncode": 0, "stdout": "OK [compiler_measurement] (main.phos) | module: 2/3 neu | rustc: 7 ms | cache: 12 KB\n", "stderr": "", "timeout": False, "output_truncated": False}
        self.assertTrue(measure.expected_check(good))
        self.assertFalse(measure.expected_check(dict(good, stdout="unrelated success\n")))
        self.assertFalse(measure.expected_check(dict(good, stdout=good["stdout"].replace("2/3", "2/2"))))
        self.assertFalse(measure.expected_check(dict(good, stdout=good["stdout"].replace("2/3", "4/3"))))

    def test_real_timing_format_and_missing_protocol(self):
        parsed = measure.timings(
            "Timings (ms, wall): 12.345\n"
            "timing lexing 2 0.100 0.050\n"
            "process rustc-with-link attempted=1 launched=1 completed=1 failed=0\n"
            "cache-total build-dev-module hits=2 misses=1 invalidated=0\n"
        )
        self.assertEqual(parsed["wall_ms"], 12.345)
        self.assertEqual(parsed["phases"]["lexing"]["calls"], 2)
        self.assertEqual(parsed["processes"]["rustc-with-link"]["completed"], 1)
        self.assertEqual(parsed["cache"]["build-dev-module"]["hits"], 2)
        self.assertIsNone(measure.timings("some unrelated output"))

    def test_invalid_result_never_enters_speed_summary(self):
        valid = {"returncode": 0, "stdout": "7\n", "stderr": "", "timeout": False, "output_truncated": False}
        self.assertTrue(measure.expected_program(valid, "7\n"))
        self.assertFalse(measure.expected_program(valid, "8\n"))
        self.assertFalse(measure.expected_program(dict(valid, timeout=True), "7\n"))
        passing_test = dict(valid, stdout="1 Tests, 0 fehlgeschlagen\n")
        self.assertTrue(measure.expected_test(passing_test))
        self.assertFalse(measure.expected_test(passing_test, changed=True))
        self.assertFalse(measure.expected_test(dict(passing_test, stdout="11 Tests, 0 fehlgeschlagen")))
        failing_test = dict(valid, returncode=1, stdout="1 Tests, 1 fehlgeschlagen\n",
                            stderr="FAILED positive result (main.phos:4)\nassert wrapped() == 7 fehlgeschlagen\n")
        self.assertTrue(measure.expected_test(failing_test, changed=True))
        self.assertFalse(measure.expected_test(dict(failing_test, stderr="unrelated crash"), changed=True))
        row = dict(command="build", profile="dev", phase="warm", elapsed_ns=100, valid=False)
        summary = measure.summarize([row, dict(row, elapsed_ns=200, valid=True)])[0]
        self.assertEqual(summary["valid_samples"], 1)
        self.assertEqual(summary["invalid_samples"], 1)
        self.assertEqual(summary["median_ns"], 200)
        self.assertIsNone(measure.summarize([row])[0]["median_ns"])

    def test_relocated_report_guard_still_uses_repository_root(self):
        root = measure.CHECKOUT_ROOT
        self.assertTrue((root / "phos" / "Cargo.toml").is_file())
        self.assertTrue((root / "AGENTS.md").is_file())
        with tempfile.TemporaryDirectory(dir=root) as local, tempfile.TemporaryDirectory() as external:
            for harness in (graph_matrix, import_cost):
                inside = Path(local) / "report.json"
                outside = Path(external) / "report.json"
                args = ["--phos", str(Path(sys.executable).resolve()), "--report"]
                error = io.StringIO()
                with contextlib.redirect_stderr(error), self.assertRaises(SystemExit):
                    harness.arguments(args + [str(inside)])
                self.assertIn("report must be outside the checkout", error.getvalue())
                self.assertEqual(harness.arguments(args + [str(outside)]).report, outside)
                self.assertFalse(inside.exists() or outside.exists())

    def test_report_does_not_overwrite(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "existing.json"
            path.write_text("untouched")
            with self.assertRaises(measure.argparse.ArgumentTypeError):
                measure.report_path(str(path))
            self.assertEqual(path.read_text(), "untouched")


if __name__ == "__main__":
    unittest.main()
