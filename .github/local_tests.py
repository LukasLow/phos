"""Use the CI selectors on the working tree, including untracked files."""
import os
from pathlib import Path
import re
import subprocess
import sys

import ci


def revision(*args):
    result = subprocess.run(["git", *args], stdout=subprocess.PIPE, text=True)
    return result.stdout.strip() if result.returncode == 0 else ""


def last_release():
    tags = ci.git("tag", "--merged", "HEAD", "--sort=-version:refname").decode().splitlines()
    return next((t for t in tags if re.fullmatch(r"v\d+\.\d+\.\d+", t)), "")


def baseline(requested):
    if requested and requested != "release":
        base = revision("rev-parse", "--verify", "--end-of-options", requested + "^{commit}")
        if not base:
            raise SystemExit(f"Unknown test base: {requested}")
        return base
    if requested == "release" or revision("branch", "--show-current") == "main":
        tag = last_release()
        if tag or requested == "release":
            return tag
    return revision("merge-base", "origin/main", "HEAD")


def changed(base):
    data = ci.git("diff", "--no-renames", "--name-only", "-z", base, "--")
    data += ci.git("ls-files", "-z", "--others", "--exclude-standard")
    return sorted({Path(os.fsdecode(p)) for p in data.split(b"\0") if p})


def main(command):
    requested = os.getenv("BASE", "")
    full = command == "test-all"
    if not full and requested in ("", "release") and os.getenv("OFFLINE") != "1":
        if subprocess.run(["git", "fetch", "--quiet", "origin",
                           "refs/heads/main:refs/remotes/origin/main", "refs/tags/v*:refs/tags/v*"],
                          env=dict(os.environ, GIT_TERMINAL_PROMPT="0")).returncode:
            print("Fetch failed. Using local refs.", file=sys.stderr)
    base = "" if full else baseline(requested)
    paths = changed(base) if base else []
    print("Base:", base or "full suite")
    if base and not paths:
        print("No changes. Use make test-all for the full suite.")
        return
    mode, docs = ci.route(paths)
    filters = ci.isolated_suites({p for p in paths if p.parent == Path("phos/tests")
                                  and p.suffix == ".rs"}) if mode == "tests" else []
    print("Checks:", mode, *filters, "+ documentation" if docs and mode != "docs" else "")
    if mode in ("full", "stdlib"):
        root = Path("stdlib")
        selected = paths if mode == "stdlib" else []
        for source in sorted(ci.affected_files(root, ci.packages(root), selected)):
            print(source)
    if command == "test-plan":
        return
    sys.stdout.flush()
    if docs:
        ci.check_docs(paths)
    if mode == "full":
        subprocess.run([sys.executable, "-B", ".github/test_ci.py"], check=True)
    if mode in ("full", "tests"):
        def cargo(*args):
            subprocess.run(["cargo", *args], cwd="phos", check=True)
        cargo("fmt", "--all", "--", "--check")
        cargo("clippy", "--workspace", "--locked", "--all-targets", "--", "-D", "warnings")
        target = ["--test", "suite"] if filters else ["--workspace"]
        cargo("test", "--locked", *target, "--", "--include-ignored", *filters)
    if mode in ("full", "stdlib"):
        ci.check_stdlib(root, selected)


if __name__ == "__main__":
    main(sys.argv[1])
