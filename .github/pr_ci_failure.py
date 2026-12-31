"""Return the current PR to draft after a failed review CI run."""
import json
import os
from pathlib import Path
import subprocess


FAILURES = {"failure", "timed_out"}
CI_PATH = ".github/workflows/ci.yml"


def api(*args):
    return json.loads(subprocess.check_output(["gh", "api", *args]))


def current_failed_run(run, repository):
    endpoint = f"repos/{repository}/actions/workflows/ci.yml/runs"
    pages = api(endpoint, "--method", "GET", "--paginate", "--slurp",
                "-f", "event=pull_request", "-f", f"branch={run['head_branch']}",
                "-f", f"head_sha={run['head_sha']}", "-f", "per_page=100")
    runs = [candidate for page in pages for candidate in page["workflow_runs"]
            if (candidate["head_repository"] or {}).get("id") == run["head_repository"]["id"]]
    if not runs:
        return False
    latest = max(runs, key=lambda candidate: candidate["run_number"])
    return (latest["id"] == run["id"] and latest["run_attempt"] == run["run_attempt"]
            and latest["conclusion"] in FAILURES)


def matching_pull_request(run, repository):
    # GitHub can omit pull_requests for fork runs. Match the fork ID, branch and
    # commit, and include closed PRs so a reused source cannot pick a different PR.
    fork = run["head_repository"]
    pages = api(f"repos/{repository}/pulls", "--method", "GET", "--paginate", "--slurp",
                "-f", "state=all", "-f", f"head={fork['owner']['login']}:{run['head_branch']}",
                "-f", "per_page=100")
    associated = {pr["number"] for pr in run["pull_requests"]}
    matches = [
        pr for page in pages for pr in page
        if pr["head"]["repo"] is not None
        and pr["head"]["repo"]["id"] == fork["id"]
        and pr["head"]["ref"] == run["head_branch"]
        and pr["head"]["sha"] == run["head_sha"]
        and (not associated or pr["number"] in associated)
    ]
    if len(matches) == 1 and matches[0]["state"] == "open":
        return matches[0]
    return None


def draft_failed_pr(run, repository):
    if (run["path"] != CI_PATH or run["event"] != "pull_request"
            or run["conclusion"] not in FAILURES or run["head_repository"] is None):
        return False

    pr = matching_pull_request(run, repository)
    if pr is None or not current_failed_run(run, repository):
        return False

    node = api("graphql", "-f", f"id={pr['node_id']}", "-f", """query=
        query($id: ID!) {
          node(id: $id) {
            ... on PullRequest {
              state
              isDraft
              headRefOid
              timelineItems(itemTypes: [READY_FOR_REVIEW_EVENT], last: 1) {
                nodes { ... on ReadyForReviewEvent { createdAt } }
              }
            }
          }
        }
        """)["data"]["node"]
    if (node is None or node["state"] != "OPEN" or node["isDraft"]
            or node["headRefOid"] != run["head_sha"]):
        return False

    ready_events = node["timelineItems"]["nodes"]
    if not ready_events or ready_events[0]["createdAt"] > run["created_at"]:
        return False

    result = api("graphql", "-f", f"id={pr['node_id']}", "-f", """query=
        mutation($id: ID!) {
          convertPullRequestToDraft(input: {pullRequestId: $id}) {
            pullRequest { isDraft }
          }
        }
        """)
    return result["data"]["convertPullRequestToDraft"]["pullRequest"]["isDraft"]


if __name__ == "__main__":
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    converted = draft_failed_pr(event["workflow_run"], os.environ["GITHUB_REPOSITORY"])
    print("Returned the pull request to draft." if converted else "No current PR to return to draft.")
