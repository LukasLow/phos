import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from benchmarks.compiler import import_cost


def result(stdout, **overrides):
    return dict({"stdout": stdout, "stderr": "", "returncode": 0, "elapsed_ns": 41,
                 "timeout": False, "output_truncated": False}, **overrides)


def check_output(count):
    return f"OK [import_cost] (main.phos) | module: 0/{count} neu | rustc: 0 ms | cache: 0 B\n"


class ImportCostTests(unittest.TestCase):
    def test_fixed_fixtures_and_identity(self):
        baseline = import_cost.sources("baseline")
        hashes = set()
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            for variant in import_cost.VARIANTS:
                project = root / variant
                identity = import_cost.fixture(project, variant)
                hashes.add(identity[0])
                self.assertEqual(import_cost.snapshot(project, variant), identity)
                for name, raw in baseline.items():
                    if name != "main.phos":
                        self.assertEqual((project / name).read_bytes(), raw.encode())
                (project / "main.phos").write_bytes(b"not the original source")
                self.assertIsNone(import_cost.snapshot(project, variant))
            self.assertEqual(len(hashes), 4)
        self.assertIn("from .alpha import value", import_cost.sources("used_one")["main.phos"])
        self.assertEqual(import_cost.sources("unused_three")["main.phos"].count("import ."), 3)

    def test_observations_require_exact_success_and_identity(self):
        valid = result(check_output(4))
        self.assertTrue(import_cost.valid_check(valid, "unused_three"))
        for bad in (result("OK [other] (main.phos) | module: 0/4 neu | rustc: 0 ms | cache: 0 B\n"),
                    result(check_output(2)), result(check_output(4), returncode=1),
                    result(check_output(4), stderr="wrong"), result(check_output(4), timeout=True),
                    result(check_output(4), output_truncated=True)):
            self.assertFalse(import_cost.valid_check(bad, "unused_three"))
        rust = "fn main() { println!(\"7\"); }\n"
        self.assertTrue(import_cost.valid_emit(result(rust), rust))
        for bad in (result(rust + "\n"), result(rust, returncode=1), result(rust, stderr="wrong"),
                    result(rust, output_truncated=True), result("\ufffd" + rust)):
            self.assertFalse(import_cost.valid_emit(bad, rust))
        self.assertFalse(import_cost.valid_emit(result("arbitrary text"), None))
        self.assertTrue(import_cost.valid_program(result("7\n")))
        self.assertFalse(import_cost.valid_program(result("8\n")))
        self.assertFalse(import_cost.valid_program(result("7\n", stderr="wrong")))
        self.assertIsNone(import_cost.output_info(result("\ufffd"), False)["stdout_bytes"])

    def test_rotation_warmups_and_invalid_samples(self):
        calls = []
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            def prepare(binary, case, stdlib, profile, variant, timeout):
                return {"valid": True}, ("fixture", {}), "reference"
            def one(binary, case, stdlib, profile, variant, command, identity, reference,
                    timeout, repetition=None):
                calls.append((variant, command, repetition))
                return dict(profile=profile, command=command, variant=variant, valid=True,
                            elapsed_ns=41) if repetition else {"valid": True}
            with patch.object(import_cost, "prepare", side_effect=prepare), patch.object(import_cost, "measure_one", side_effect=one):
                _, warmups, samples, complete = import_cost.run_profile(None, root, None, "dev", 2, 60)
            self.assertTrue(complete)
            self.assertEqual(len(warmups), 8)
            self.assertTrue(all("elapsed_ns" not in row for row in warmups))
            self.assertEqual(len(samples), 16)
            self.assertEqual(calls[8:12], [(v, "check", 1) for v in import_cost.VARIANTS])
            self.assertEqual(calls[12:16], [(v, "emit", 1) for v in import_cost.rotated(1)])
            self.assertEqual(calls[16:20], [(v, "check", 2) for v in import_cost.rotated(1)])
            invalid = dict(samples[0], valid=False, elapsed_ns=999)
            summary = next(row for row in import_cost.summarize([*samples, invalid])
                           if row["command"] == "check" and row["variant"] == "baseline")
            self.assertEqual((summary["median_ns"], summary["invalid_samples"]), (41, 1))
            with patch.object(import_cost, "prepare", side_effect=prepare), patch.object(import_cost, "measure_one", return_value={"valid": False}) as observe:
                _, warmups, samples, complete = import_cost.run_profile(None, root, None, "dev", 1, 60)
            self.assertFalse(complete)
            self.assertEqual(observe.call_count, 8)
            self.assertEqual(samples, [])

    def test_changed_source_is_not_measured(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            identity = import_cost.fixture(root / "project", "baseline")
            (root / "project" / "alpha.phos").write_bytes(b"changed")
            with patch.object(import_cost, "invoke") as invoke:
                row = import_cost.measure_one(None, root, None, "dev", "baseline", "check",
                                              identity, None, 60, 1)
            invoke.assert_not_called()
            self.assertFalse(row["valid"])
            self.assertIsNone(row["elapsed_ns"])


if __name__ == "__main__":
    unittest.main()
