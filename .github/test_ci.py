"""Offline regression tests for the GitHub Actions helpers."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ci import packages, route, selected
from pr_ci_failure import draft_failed_pr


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


class FailedReviewCI(unittest.TestCase):
    def setUp(self):
        fork = {"id": 10, "owner": {"login": "contributor"}}
        self.workflow_run = {
            "id": 20,
            "path": ".github/workflows/ci.yml",
            "event": "pull_request",
            "conclusion": "failure",
            "head_branch": "fix/branch",
            "head_sha": "a" * 40,
            "head_repository": fork,
            "pull_requests": [],
            "run_number": 3,
            "run_attempt": 1,
            "created_at": "2026-12-31T12:00:00Z",
        }
        self.pr = {
            "number": 30,
            "node_id": "PR_30",
            "state": "open",
            "head": {"repo": fork, "ref": "fix/branch", "sha": self.workflow_run["head_sha"]},
        }
        self.node = {
            "state": "OPEN",
            "isDraft": False,
            "headRefOid": self.workflow_run["head_sha"],
            "timelineItems": {"nodes": [{"createdAt": "2026-12-31T12:00:00Z"}]},
        }

    def test_failed_fork_run_returns_ready_pr_to_draft(self):
        responses = [
            [[self.pr]],
            [{"workflow_runs": [self.workflow_run]}],
            {"data": {"node": self.node}},
            {"data": {"convertPullRequestToDraft": {"pullRequest": {"isDraft": True}}}},
        ]
        for conclusion in ("failure", "timed_out"):
            with self.subTest(conclusion=conclusion):
                self.workflow_run["conclusion"] = conclusion
                with patch("pr_ci_failure.api", side_effect=responses) as api:
                    self.assertTrue(draft_failed_pr(self.workflow_run, "owner/phos"))
                self.assertEqual(api.call_count, 4)
                args = api.call_args.args
                self.assertIn("id=PR_30", args)
                self.assertIn("convertPullRequestToDraft", args[-1])

    def test_ignores_non_failures_and_non_pr_runs(self):
        for changes in ({"conclusion": "success"}, {"conclusion": "cancelled"},
                        {"conclusion": "action_required"}, {"event": "push"}):
            with self.subTest(changes=changes), patch("pr_ci_failure.api") as api:
                self.assertFalse(draft_failed_pr(self.workflow_run | changes, "owner/phos"))
                api.assert_not_called()

    def test_ignores_ambiguous_or_changed_source(self):
        for prs in ([self.pr, self.pr | {"number": 31, "state": "closed"}],
                    [self.pr | {"head": self.pr["head"] | {"sha": "b" * 40}}],
                    [self.pr | {"head": self.pr["head"] | {"repo": {"id": 11}}}]):
            with self.subTest(prs=prs), patch("pr_ci_failure.api", side_effect=[[prs]]) as api:
                self.assertFalse(draft_failed_pr(self.workflow_run, "owner/phos"))
                self.assertEqual(api.call_count, 1)

    def test_ignores_superseded_workflow_runs_and_attempts(self):
        for latest in (self.workflow_run | {"id": 21, "run_number": 4, "conclusion": "success"},
                       self.workflow_run | {"run_attempt": 2, "conclusion": None}):
            responses = [[[self.pr]], [{"workflow_runs": [latest]}]]
            with self.subTest(latest=latest), patch("pr_ci_failure.api", side_effect=responses) as api:
                self.assertFalse(draft_failed_pr(self.workflow_run, "owner/phos"))
                self.assertEqual(api.call_count, 2)

    def test_rechecks_current_pr_and_latest_ready_transition(self):
        for changes in ({"state": "CLOSED"}, {"isDraft": True}, {"headRefOid": "b" * 40},
                        {"timelineItems": {"nodes": []}},
                        {"timelineItems": {"nodes": [{"createdAt": "2026-12-31T12:00:01Z"}]}}):
            responses = [[[self.pr]], [{"workflow_runs": [self.workflow_run]}],
                         {"data": {"node": self.node | changes}}]
            with self.subTest(changes=changes), patch("pr_ci_failure.api", side_effect=responses) as api:
                self.assertFalse(draft_failed_pr(self.workflow_run, "owner/phos"))
                self.assertEqual(api.call_count, 3)


if __name__ == "__main__":
    unittest.main()
