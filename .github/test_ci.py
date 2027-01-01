"""Offline regression tests for the GitHub Actions helpers."""
from contextlib import chdir
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from ci import affected_files, check_stdlib, library_shards, matrix, packages, route, run_library, stdlib_matrix
from compiler_tests import SLOW_TESTS, partition
from release import validate
from local_tests import baseline, changed

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import currentque


class AdmissionQueue(unittest.TestCase):
    def test_only_newest_three_owner_assigned_prs(self):
        def event(actor, action="labeled", label=currentque.LABEL):
            return {"event": action, "actor": {"id": actor}, "label": {"name": label}}

        owner = event(currentque.OWNER_ID)
        history = {6: [owner, event(7, "unlabeled"), event(7)],
                   5: [event(7), event(7, "unlabeled"), owner, event(7, label="other")],
                   4: [owner, event(7, "unlabeled")], 3: [owner], 2: [owner]}

        def pages(path, **filters):
            if path == "issues":
                self.assertEqual(filters, dict(state="open", labels="stdlib:admission",
                                               sort="created", direction="desc"))
                yield {"number": 8}
                for n in range(7, 0, -1):
                    yield {"number": n, "title": f"module {n}", "html_url": f"url/{n}",
                           "pull_request": {}, "draft": n == 5}
            else:
                number = int(path.split("/")[1])
                self.assertNotEqual(number, 1)
                yield from history.get(number, [])

        with patch.object(currentque, "pages", pages):
            self.assertEqual([pr["number"] for pr in currentque.current_queue()], [5, 3, 2])

    def test_empty_and_unavailable_are_distinct(self):
        with patch.object(currentque, "pages", return_value=[]):
            self.assertEqual(currentque.current_queue(), [])
        with patch.object(currentque, "pages", side_effect=TimeoutError):
            with self.assertRaises(TimeoutError):
                currentque.current_queue()


class CommandLine(unittest.TestCase):
    def test_plan_command_reports_a_full_fallback(self):
        script = Path(__file__).with_name("ci.py").resolve()
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            env = dict(os.environ, RUNNER_TEMP=tmp, GITHUB_OUTPUT=str(output), BASE_SHA="")
            subprocess.run([sys.executable, "-B", script, "plan"], cwd=tmp,
                           env=env, check=True, capture_output=True)
            plan = dict(line.split("=", 1) for line in output.read_text().splitlines())
            self.assertEqual((plan["mode"], plan["docs"], plan["stdlib"]), ("full", "true", "null"))
            self.assertTrue(json.loads(plan["matrix"])["include"])


class Selection(unittest.TestCase):
    def test_routes(self):
        for changed, expected in [
            ([], ("full", True)),
            (["README.md", ".spec/stdlib/.index/web/http.toml"], ("docs", True)),
            ([".changie.yaml", ".changes/unreleased/Added.yaml"], ("docs", True)),
            ([".changes/unreleased/Fixed.yaml", "stdlib/web/http/server.phos"], ("stdlib", True)),
            ([".changes/unreleased/Added.yaml", "phos/src/main.rs"], ("full", True)),
            (["stdlib/format/json/README.md"], ("docs", True)),
            (["stdlib/format/json/__init__.phos"], ("stdlib", False)),
            (["README.md", "stdlib/web/http/socket.c"], ("stdlib", True)),
            (["phos/tests/api-search.rs"], ("tests", False)),
            (["phos/tests/api-search.rs", "stdlib/core/compute.phos"], ("tests", False)),
            (["phos/tests/cli-project.rs"], ("full", True)),
            (["phos/tests/codegen-tests.rs"], ("full", True)),
            (["phos/tests/suite.rs"], ("full", True)),
            (["phos/Cargo.lock"], ("full", True)),
            (["phos/build.rs"], ("full", True)),
            (["phos/src/main.rs", "stdlib/format/json/value.phos"], ("full", True)),
            ([".github/workflows/ci.yml"], ("full", True)),
        ]:
            with self.subTest(changed=changed):
                self.assertEqual(route([Path(name) for name in changed]), expected)

    def test_reverse_dependencies_and_nested_packages(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "stdlib"
            for name, source in {
                "format/json": "",
                "web/http": "from format:json import encode",
                "web/http/parser": "import:\n    web:http as client",
                "app/config": "comptime if build:profile == \"prod\":\n    import web:http:parser time:clock",
                "time/clock": "",
                "time/clock/.dev/bench": "import format:json",
            }.items():
                folder = root / name
                folder.mkdir(parents=True)
                (folder / "__init__.phos").write_text(source)
            files = packages(root)
            self.assertEqual(len(files), 5)
            changes = [root / "format/json/__init__.phos"]
            self.assertEqual(affected_files(root, files, changes),
                             {p / "__init__.phos" for p in files if p != root / "time/clock"})
            self.assertEqual(affected_files(root, files, [root / "old/deleted/__init__.phos"]),
                             set().union(*files.values()))
            self.assertEqual(affected_files(root, files, []), set().union(*files.values()))

    def test_file_to_folder_move_preserves_importers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "web").mkdir()
            (root / "app").mkdir()
            client = root / "app/client.phos"
            client.write_text("import web:http")
            http = root / "web/http"
            single = http.with_suffix(".phos")
            single.write_text("def status() -> Int:\n    return 200")
            expected = {single, client}
            self.assertEqual(affected_files(root, packages(root), [single]), expected)
            http.mkdir()
            entry = http / "__init__.phos"
            single.rename(entry)
            self.assertEqual(affected_files(root, packages(root), [entry]), {entry, client})
            single.touch()
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                packages(root)

    def test_file_dependencies(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            module = root / "format/json"
            module.mkdir(parents=True)
            leaf = module / "value.phos"
            leaf.touch()
            other = module / "other.phos"
            other.touch()
            entry = module / "__init__.phos"
            entry.write_text("from .value import parse")
            consumer = root / "format/read.phos"
            consumer.write_text("import format:json")
            files = packages(root)
            self.assertEqual(affected_files(root, files, [leaf]), {leaf, entry, consumer})
            self.assertEqual(affected_files(root, files, [other]), {other})
            other.write_text("import .missing")
            self.assertEqual(affected_files(root, files, [leaf]), {leaf, entry, consumer, other})

    def test_structure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "web").mkdir()
            (root / "web/__init__.phos").touch()
            (root / "web/helper.phos").touch()
            self.assertEqual(list(packages(root)), [root / "web"])
            (root / "web.phos").touch()
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                packages(root)

    def test_flat_file_and_folder_share_a_shard_and_consumers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bit = root / "bit.phos"
            bit.touch()
            (root / "client.phos").write_text("import bit as flags")
            (root / "other.phos").write_text("import:\n    client")
            (root / "unused.phos").touch()
            expected = [{"lib": name} for name in ("bit", "client", "other")]
            self.assertEqual(library_shards(root, [bit]), expected)
            with patch("ci.subprocess.run") as run:
                run_library(root, {"lib": "bit"}, Path("phos"))
                self.assertEqual(run.call_count, 2)
            (root / "bit").mkdir()
            bit.rename(root / "bit/__init__.phos")
            (root / "bit/__init__.phos").write_text("from ._internal:value include read")
            (root / "bit/_internal").mkdir()
            leaf = root / "bit/_internal/value.phos"
            leaf.touch()
            self.assertIn(leaf, packages(root)[root / "bit"])
            self.assertEqual(library_shards(root, [leaf]), expected)
            folder = leaf.with_suffix("")
            folder.mkdir()
            moved = leaf.rename(folder / "__init__.phos")
            self.assertIn(moved, packages(root)[root / "bit"])
            self.assertEqual(library_shards(root, [moved]), expected)


class CompilerTests(unittest.TestCase):
    def test_release_plan_ignores_diff(self):
        script = Path(__file__).with_name("ci.py").resolve()
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            env = dict(os.environ, GITHUB_OUTPUT=str(output), GITHUB_EVENT_NAME="pull_request",
                       PR_ACTION="closed", BASE_SHA="a" * 40)
            subprocess.run([sys.executable, "-B", script, "plan"], cwd=tmp,
                           env=env, check=True, capture_output=True)
            plan = dict(line.split("=", 1) for line in output.read_text().splitlines())
            self.assertEqual(json.loads(plan["matrix"]), matrix("full", True))

    def test_partition(self):
        names = [f"example::case_{i}" for i in range(401)]
        listing = "".join(f"{n}: test\n" for n in names)
        jobs = matrix("full", False)["include"]
        parts = [partition(listing, j["index"], j["count"]) for j in jobs if j["task"] == "suite"]
        self.assertCountEqual([n for group in parts for n in group], names)
        self.assertEqual(len(parts), 3)
        with self.assertRaises(ValueError):
            partition("", 0, 3)

    def test_expensive_cases_are_distributed(self):
        ordinary = [f"example::case_{i}" for i in range(14)]
        names = ordinary + sorted(SLOW_TESTS)
        listing = "".join(f"{n}: test\n" for n in reversed(names))
        parts = [partition(listing, i, 3) for i in range(3)]
        self.assertCountEqual([n for group in parts for n in group], names)
        self.assertTrue(all(len(set(group) & SLOW_TESTS) == 1 for group in parts))
        self.assertLessEqual(max(map(len, parts)) - min(map(len, parts)), 1)
        self.assertEqual(parts, [partition("".join(f"{n}: test\n" for n in names), i, 3)
                                 for i in range(3)])

        # Removed or newly added tests must not be skipped or manufactured.
        changed = ordinary + ["new::test"] + sorted(SLOW_TESTS)[:2]
        listing = "".join(f"{n}: test\n" for n in changed)
        for count in (1, 2, 3, 4):
            groups = [partition(listing, i, count) for i in range(count)]
            self.assertCountEqual([n for group in groups for n in group], changed)
            self.assertLessEqual(max(map(len, groups)) - min(map(len, groups)), 1)
        with self.assertRaises(ValueError):
            partition(listing + "new::test: test\n", 0, 3)

    def test_release(self):
        jobs = matrix("full", True)["include"]
        self.assertEqual({j["os"] for j in jobs}, {"ubuntu-latest", "windows-latest", "macos-latest"})
        self.assertTrue(all(j["task"] == "all" for j in jobs))
        self.assertEqual(validate("release/v0.1.0", "0.0.9", "0.1.0"), "v0.1.0")
        for branch, previous in [("topic", "0.0.1"), ("release/v0.1.0", "0.1.0"),
                                 ("release/v0.1.0", "0.2.0"), ("release/v0.1.1", "0.0.1")]:
            with self.assertRaises(ValueError):
                validate(branch, previous, "0.1.0")


class LocalSelection(unittest.TestCase):
    def test_release_and_branch_working_tree(self):
        with tempfile.TemporaryDirectory() as tmp, chdir(tmp):
            def git(*args):
                return subprocess.check_output(["git", "-c", "user.name=Test",
                    "-c", "user.email=test@example.org", "-c", "commit.gpgsign=false",
                    *args], text=True).strip()

            git("init", "-q", "-b", "main")
            Path("old.md").write_text("first")
            git("add", "old.md")
            git("commit", "-qm", "base")
            sha = git("rev-parse", "HEAD")
            git("update-ref", "refs/remotes/origin/main", sha)
            self.assertEqual(baseline(""), sha)
            self.assertEqual(baseline("release"), "")
            git("tag", "v0.1.0")
            git("tag", "v2.0.0-rc1")
            self.assertEqual(baseline(""), "v0.1.0")
            git("switch", "-qc", "feature")
            git("rm", "-q", "old.md")
            git("commit", "-qm", "remove file")
            Path("added.md").write_text("staged")
            git("add", "added.md")
            Path("new.md").write_text("new")
            self.assertEqual(baseline(""), sha)
            self.assertEqual(baseline("release"), "v0.1.0")
            self.assertEqual(changed(sha), [Path("added.md"), Path("new.md"), Path("old.md")])
            self.assertEqual(baseline("HEAD"), git("rev-parse", "HEAD"))


class StandardLibraryChecks(unittest.TestCase):
    def test_matrix_selects_consumers_once_across_libraries(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "stdlib"
            for name, code in {
                "core/compute/popcount": "",
                "core/compute/rotate": "",
                "core/compute/__init__": "from .popcount include popcount",
                "bit": "import core:compute",
                "web/http": "from bit import length",
                "web/path": "",
                "fs/file": "",
            }.items():
                file = root / (name + ".phos")
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(code)
            edit = root / "core/compute/popcount.phos"
            cli = Path("phos/src/cli/args/api/search.rs")
            partial = stdlib_matrix(root, [edit, cli], False)
            self.assertEqual(partial, {"os": ["ubuntu-latest"], "shard": [
                {"lib": "bit"},
                {"lib": "core", "files": ["compute/__init__.phos", "compute/popcount.phos"]},
                {"lib": "web", "files": ["http.phos"]}]})
            self.assertIsNone(matrix("stdlib", False))
            self.assertIsNone(stdlib_matrix(root, [cli], False))
            self.assertIsNone(stdlib_matrix(root, [Path("README.md")], False))
            full = stdlib_matrix(root, [edit], True)
            self.assertEqual(len(full["os"]), 3)
            self.assertEqual(full["shard"], [{"lib": n} for n in ("bit", "core", "fs", "web")])
            for paths in ([], [root / "old/deleted.phos"], [Path("phos/src/lib/_rust.rs")],
                          [Path(".github/ci.py"), edit]):
                self.assertEqual(stdlib_matrix(root, paths, False)["shard"], full["shard"])

    def test_worker_reuses_cli_and_rejects_empty_or_foreign_targets(self):
        with tempfile.TemporaryDirectory() as tmp, patch("ci.subprocess.run") as run:
            root = Path(tmp)
            (root / "web").mkdir()
            for name in ("http", "path"):
                (root / f"web/{name}.phos").write_text('test "public":\n    assert true\n')
            binary = Path("download/phos")
            run_library(root, {"lib": "web", "files": ["http.phos"]}, binary)
            commands = [call.args[0] for call in run.call_args_list]
            self.assertTrue(all(c[0] == binary for c in commands))
            self.assertEqual([(c[1], c[-1]) for c in commands],
                             [(c, p) for p in ("dev", "prod") for c in ("build", "test")])
            self.assertTrue(all(c[2] == root / "web/http.phos" for c in commands if c[1] == "test"))
            for shard in ({"lib": "unknown"}, {"lib": "web", "files": []},
                          {"lib": "web", "files": ["../net/ip.phos"]}):
                with self.assertRaises(ValueError):
                    run_library(root, shard, binary)

    def test_one_build_and_each_library_owns_its_tests(self):
        with tempfile.TemporaryDirectory() as tmp, patch("ci.subprocess.run") as run:
            root = Path(tmp)
            for name, imports in [("net/ip", ""), ("web/http", "import net:ip"), ("fs/file", "")]:
                src = root / (name + ".phos")
                src.parent.mkdir()
                src.write_text(imports + '\ntest "example":\n    assert true\n')
            check_stdlib(root, [root / "net/ip.phos"])
            commands = [call.args[0] for call in run.call_args_list]
            self.assertEqual(sum(cmd[0] == "cargo" for cmd in commands), 1)
            self.assertCountEqual([(cmd[2], cmd[-1]) for cmd in commands if cmd[1] == "test"],
                                  [(root / file, profile) for file in ("net/ip.phos", "web/http.phos")
                                   for profile in ("dev", "prod")])
            homes = {call.kwargs["env"]["PHOS_HOME"] for call in run.call_args_list
                     if call.args[0][1] == "test"}
            self.assertEqual(len(homes), 2)

    def test_empty_stdlib_needs_no_compiler_build(self):
        with tempfile.TemporaryDirectory() as tmp, patch("ci.subprocess.run") as run:
            check_stdlib(Path(tmp), [])
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
