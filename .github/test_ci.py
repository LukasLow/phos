"""Offline regression tests for the GitHub Actions helpers."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from ci import check_stdlib, packages, route, selected


class CommandLine(unittest.TestCase):
    def test_plan_command_reports_a_full_fallback(self):
        script = Path(__file__).with_name("ci.py").resolve()
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            env = dict(os.environ, RUNNER_TEMP=tmp, GITHUB_OUTPUT=str(output), BASE_SHA="")
            subprocess.run([sys.executable, "-B", script, "plan"], cwd=tmp,
                           env=env, check=True, capture_output=True)
            self.assertEqual(output.read_text(), "mode=full\ndocs=true\n")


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
            changes = [root / "format/json/encode.phos"]
            self.assertEqual(selected(root, files, changes), set(files) - {root / "time/clock"})
            self.assertEqual(selected(root, files, [root / "old/deleted/__init__.phos"]), set(files))
            self.assertEqual(selected(root, files, []), set(files))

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
            expected = {http, client.with_suffix("")}
            self.assertEqual(selected(root, packages(root), [single]), expected)
            http.mkdir()
            entry = http / "__init__.phos"
            single.rename(entry)
            self.assertEqual(selected(root, packages(root), [entry]), expected)
            single.touch()
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                packages(root)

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


class StandardLibraryChecks(unittest.TestCase):
    def test_empty_stdlib_needs_no_compiler_build(self):
        with tempfile.TemporaryDirectory() as tmp, patch("ci.subprocess.run") as run:
            check_stdlib(Path(tmp), [])
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
