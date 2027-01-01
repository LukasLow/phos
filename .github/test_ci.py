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

from ci import affected_files, check_stdlib, matrix, packages, route
from compiler_tests import partition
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
            self.assertTrue(output.read_text().startswith("mode=full\ndocs=true\nmatrix="))
            self.assertTrue(json.loads(output.read_text().split("matrix=")[1])["include"])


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
            with self.assertRaises(ValueError):
                packages(root)
            (root / "web/__init__.phos").unlink()
            (root / "web/http").mkdir()
            (root / "web/http/handler.phos").touch()
            with self.assertRaises(ValueError):
                packages(root)


class CompilerTests(unittest.TestCase):
    def test_release_plan_ignores_diff(self):
        script = Path(__file__).with_name("ci.py").resolve()
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            env = dict(os.environ, GITHUB_OUTPUT=str(output), GITHUB_EVENT_NAME="pull_request",
                       PR_ACTION="closed", BASE_SHA="a" * 40)
            subprocess.run([sys.executable, "-B", script, "plan"], cwd=tmp,
                           env=env, check=True, capture_output=True)
            self.assertEqual(json.loads(output.read_text().split("matrix=")[1]),
                             matrix("full", True))

    def test_partition(self):
        names = [f"example::case_{i}" for i in range(401)]
        listing = "".join(f"{n}: test\n" for n in names)
        jobs = matrix("full", False)["include"]
        parts = [partition(listing, j["index"], j["count"]) for j in jobs if j["task"] == "suite"]
        self.assertCountEqual([n for group in parts for n in group], names)
        self.assertEqual(len(parts), 3)
        with self.assertRaises(ValueError):
            partition("", 0, 3)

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
