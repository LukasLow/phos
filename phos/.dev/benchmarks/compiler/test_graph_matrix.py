import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from benchmarks.compiler import graph_matrix


def result(stdout, **overrides):
    return dict({"stdout": stdout, "stderr": "Timings (ms, wall): 1.0\ntiming lexing 1 1.0 1.0\n",
                 "returncode": 0, "elapsed_ns": 10, "timeout": False,
                 "output_truncated": False}, **overrides)


class GraphMatrixTests(unittest.TestCase):
    def test_scales_and_graphs_are_deterministic(self):
        for size in graph_matrix.LINE_SCALES:
            files, expected, count = graph_matrix.sources("scale", size, 4)
            self.assertEqual(files["main.phos"].count("\n"), size)
            self.assertEqual(files["main.phos"].count("total = total + 1"), size - 7)
            self.assertEqual((expected, count), ("7\n", 1))
        for size in graph_matrix.GRAPH_SIZES:
            many, expected, count = graph_matrix.sources("many", 1000, size)
            self.assertEqual((expected, count, len(many)), ("7\n", size + 1, size + 2))
            self.assertEqual(many["main.phos"].count("import .node_"), size)
            chain, expected, count = graph_matrix.sources("chain", 1000, size)
            self.assertEqual((expected, count, len(chain)), ("7\n", size + 1, size + 2))
            for i in range(1, size):
                self.assertIn(f"import .node_{i-1:04d} as previous", chain[f"node_{i:04d}.phos"])
        with self.assertRaises(ValueError):
            graph_matrix.sources("scale", 1001, 4)

    def test_exact_edits_and_unchanged_source_markers(self):
        for case, changed, expected in (
                ("signature", {"helper.phos", "middle.phos"}, "8\n"),
                ("import", {"middle.phos"}, "8\n"),
                ("comment", {"helper.phos"}, "7\n"),
                ("constant", {"helper.phos"}, "8\n")):
            before, output, modules = graph_matrix.sources(case, 1000, 4)
            after, edited, edited_modules = graph_matrix.sources(case, 1000, 4, True)
            self.assertEqual((output, edited, modules, edited_modules), ("7\n", expected, 3, 3))
            self.assertEqual({name for name in before if before[name] != after[name]}, changed)
            with tempfile.TemporaryDirectory() as work:
                root = Path(work) / "project"
                old = graph_matrix.write_sources(root, before)
                new = graph_matrix.write_sources(root, after, before)
                self.assertNotEqual(old[0], new[0])
                for name in before.keys() - changed:
                    self.assertEqual(old[1][name], new[1][name])
                self.assertEqual(graph_matrix.snapshot(root, after), new)
                (root / "main.phos").write_bytes(b"unexpected")
                self.assertIsNone(graph_matrix.snapshot(root, after))
                with self.assertRaises(RuntimeError):
                    graph_matrix.write_sources(root, before, after)

    def test_exact_check_and_program_validation(self):
        good = result("OK [graph_matrix] (main.phos) | module: 2/3 neu | rustc: 7 ms | cache: 12 KB\n")
        self.assertTrue(graph_matrix.valid_check(good, 3))
        self.assertFalse(graph_matrix.valid_check(good, 4))
        for flags in [{"returncode": 1}, {"output_truncated": True}, {"timeout": True},
                      {"stdout": "OK [other]"}]:
            self.assertFalse(graph_matrix.valid_check(dict(good, **flags), 3))
        self.assertTrue(graph_matrix.valid_program(result("8\n", stderr=""), "8\n"))
        self.assertFalse(graph_matrix.valid_program(result("7\n", stderr=""), "8\n"))
        self.assertFalse(graph_matrix.valid_program(result("8\n"), "8\n"))

    def test_edit_matrix_retains_expected_failure_and_excludes_invalid_timing(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            observed_calls = []
            def observed(args, cwd, env, timeout):
                observed_calls.append((args, env["PHOS_HOME"]))
                if len(observed_calls) < 4:
                    return result("1 Tests, 0 fehlgeschlagen\n")
                if len(observed_calls) == 4:
                    return result("1 Tests, 1 fehlgeschlagen\n", returncode=1,
                                  stderr=("FAILED positive result (main.phos:4)\n"
                                          "assert wrapped() == 7 fehlgeschlagen\n"
                                          "Timings (ms, wall): 1.0\ntiming lexing 1 1.0 1.0\n"))
                return result("1 Tests, 0 fehlgeschlagen\n")  # stale would-be success
            with patch.object(graph_matrix.measure, "observed", side_effect=observed):
                rows = graph_matrix.run_case(Path("/trusted/phos"), root, root / "empty", "signature",
                                             "test", "dev", 1000, 4, 60)
            self.assertEqual([row["phase"] for row in rows],
                             ["cold", "warm", "clean", "edited_warm", "edited_clean"])
            self.assertEqual([row["valid"] for row in rows], [True, True, True, True, False])
            self.assertEqual(rows[3]["changed_files"], ["helper.phos", "middle.phos"])
            self.assertEqual(rows[4]["changed_files"], [])
            self.assertEqual(rows[3]["source_sha256"], rows[4]["source_sha256"])
            self.assertEqual(observed_calls[0][1], observed_calls[3][1])
            self.assertNotEqual(observed_calls[3][1], observed_calls[4][1])
            invalid = next(row for row in graph_matrix.summarize(rows) if row["phase"] == "edited_clean")
            self.assertEqual(invalid["invalid_samples"], 1)
            self.assertIsNone(invalid["median_ns"])

    def test_build_rejects_stale_artifact_output(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            def observed(args, cwd, env, timeout):
                if args[1:2] == ["build"]:
                    path = Path(args[args.index("-o") + 1])
                    self.assertFalse(path.exists())
                    path.write_bytes(b"mock artifact")
                    return result("built\n")
                return result("6\n", stderr="")
            with patch.object(graph_matrix.measure, "observed", side_effect=observed):
                rows = graph_matrix.run_case(Path("/trusted/phos"), root, root / "empty", "comment",
                                             "build", "prod", 1000, 4, 60)
            self.assertEqual(len(rows), 1)
            self.assertFalse(rows[0]["valid"])
            self.assertFalse(rows[0]["program_output_matches"])


if __name__ == "__main__":
    unittest.main()
