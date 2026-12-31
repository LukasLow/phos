"""Route CI by tracked paths. Run with Python 3.11+ from the repo root."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib

SHARDS = 3


def git(*args):
    return subprocess.check_output(["git", *args])


def changes(base):
    # PR checkout is the synthetic merge commit. Compare it to the PR base.
    # A missing baseline (first push, force push, manual/nightly run) means full.
    if not base or not re.fullmatch(r"[a-f0-9]{40,64}", base) or not base.strip("0"):
        return []
    if subprocess.run(["git", "cat-file", "-e", base + "^{commit}"]).returncode:
        return []
    data = git("diff", "--no-renames", "--name-only", "-z", base, "HEAD")
    return [Path(os.fsdecode(path)) for path in data.split(b"\0") if path]


def isolated_suites(paths):
    tests = Path("phos/tests")
    if not paths or any(p.parent != tests or p.suffix != ".rs" for p in paths):
        return []
    suite = (tests / "suite.rs").read_text(encoding="utf-8")
    modules = []
    for path in sorted(paths):
        name = path.stem.replace("-", "_")
        if not re.fullmatch(r"[a-z_][a-z0-9_]*", name) or not path.is_file():
            return []
        declaration = f'mod {name};'
        if "-" in path.name:
            declaration = f'#[path = "{path.name}"]\n' + declaration
        if declaration not in suite or "#[test]" not in path.read_text(encoding="utf-8"):
            return []
        if any(f"{name}::" in other.read_text(encoding="utf-8")
               for other in tests.glob("*.rs") if other != path):
            return []
        modules.append(name + "::")
    return modules


def route(paths):
    if not paths:
        return "full", True
    # Markdown below compiler sources is packaged into the executable (the
    # offline skill guide and editor extension), not just standalone prose.
    docs = [
        p for p in paths
        if (p.suffix.lower() == ".md" and not p.is_relative_to(Path("phos/src")))
        or p.parts[0] in {".spec", "docs", ".changes", ".changie.yaml"}
    ]
    code = set(paths) - set(docs)
    if not code:
        return "docs", True
    if all(p.parts[0] == "stdlib" for p in code):
        return "stdlib", bool(docs)
    if isolated_suites(code):
        return "tests", bool(docs)
    return "full", True


def check_docs(local_changes=None):
    names = git("ls-files", "-z", "*.md", ".spec/**/*.toml").split(b"\0")
    paths = {Path(os.fsdecode(name)) for name in names if name}
    if local_changes is not None:
        paths.update(p for p in local_changes if p.suffix.lower() == ".md"
                     or (p.parts[0] == ".spec" and p.suffix == ".toml"))
        paths = {p for p in paths if p.exists()}
    for path in sorted(paths):
        text = path.read_text(encoding="utf-8")
        if path.suffix == ".toml":
            tomllib.loads(text)
            continue
        if not text.strip():
            raise ValueError(f"{path}: empty document")
        if len(re.findall(r"^\s*```", text, re.M)) % 2:
            raise ValueError(f"{path}: unterminated code fence")
        prose = re.sub(r"```.*?```|`[^`\n]*`", "", text, flags=re.S)
        for link in re.findall(r"\]\(([^)#\s]+)", prose):
            if not re.match(r"[a-z]+:|//", link, re.I) and not (path.parent / link).exists():
                raise ValueError(f"{path}: missing link target {link}")


def packages(root):
    sources = [p for p in root.rglob("*.phos")
               if not any(s.startswith(".") for s in p.relative_to(root).parts)]
    modules = {p.parent for p in sources if p.name == "__init__.phos"}
    singles = {p.with_suffix(""): p for p in sources
               if len(p.relative_to(root).parts) == 2 and p.name != "__init__.phos"}
    conflict = modules.intersection(singles)
    if conflict:
        raise ValueError(f"{min(conflict)}: ambiguous file and folder module")
    for module in modules.union(singles):
        parts = module.relative_to(root).parts
        if len(parts) < 2 or any("__" in s or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", s) for s in parts):
            raise ValueError(f"{module}: expected stdlib/<lib>/<module>/__init__.phos")
    files = {m: [] for m in sorted(modules)}
    files.update({stem: [path] for stem, path in singles.items()})
    for path in sorted(sources):
        if path.with_suffix("") in singles:
            continue
        owner = next((p for p in path.parents if p in modules), None)
        if owner is None:
            raise ValueError(f"{path}: no owning __init__.phos")
        files[owner].append(path)
    return files


def imports(text):
    # Conservative union of imports in every profile, including test sources.
    # The compiler checks the actual active paths in each profile below.
    block = None
    for raw in text.splitlines():
        line = raw.partition("#")[0].rstrip()
        if not line:
            continue
        indent = len(line) - len(line.lstrip())
        line = line.strip()
        if block is not None and indent <= block:
            block = None
        if re.fullmatch(r"import\s*:", line):
            block = indent
        elif block is not None or re.match(r"(?:from|import)\s", line):
            line = re.sub(r"\s*:\s*", ":", line)
            yield from re.findall(r"(?<!\S)(?:\.+\w+(?::\w+)*|\w+(?::\w+)+)(?=\s|$)", line)


def affected_files(root, files, changes):
    """Follow both local and stdlib imports. Uncertain changes widen coverage."""
    sources = {p for group in files.values() for p in group}
    changed = {p for p in changes if p.is_relative_to(root) and p.suffix.lower() != ".md"}
    if not changed or not changed <= sources:
        return sources

    def key(path):
        return path.parent if path.name == "__init__.phos" else path.with_suffix("")

    lookup = {key(p): p for p in sources}
    if len(lookup) != len(sources):
        return sources
    reverse = {}
    for path in sources:
        text = path.read_text(encoding="utf-8")
        if re.search(r'\b(?:embed|template|include)\b|(?:import|from)\s+"', text):
            return sources
        for target in imports(text):
            relative = len(target) - len(target.lstrip("."))
            if relative > len(path.relative_to(root).parts):
                return sources
            base = path.parents[relative - 1] if relative else root
            dep = base.joinpath(*target[relative:].split(":"))
            if dep not in lookup:
                return sources
            reverse.setdefault(lookup[dep], set()).add(path)
    pending = list(changed)
    while pending:
        for dependent in reverse.get(pending.pop(), set()) - changed:
            changed.add(dependent)
            pending.append(dependent)
    return changed


def check_stdlib(root, paths):
    files = packages(root)
    affected = affected_files(root, files, paths)
    targets = sorted(module for module, group in files.items() if affected.intersection(group))
    print("Selected modules:", [str(p) for p in targets], flush=True)
    if not targets:
        return

    # Assign every selected file to its own library once. The dependency
    # traversal above is finished before any worker starts.
    groups = {}
    for module in targets:
        lib = module.relative_to(root).parts[0]
        groups.setdefault(lib, []).append(module)

    with tempfile.TemporaryDirectory() as tmp:
        build_env = dict(os.environ, PHOS_BUNDLE_DIR=str(Path(tmp) / "no-bundle"))
        subprocess.run(["cargo", "build", "--locked", "--bin", "phos"],
                       cwd="phos", env=build_env, check=True)
        executable = "phos.exe" if os.name == "nt" else "phos"
        binary = Path("phos/target/debug", executable).resolve()

        def run_lib(lib):
            work = Path(tmp) / lib
            work.mkdir()
            env = dict(os.environ, PHOS_STDLIB=str(root.resolve()), PHOS_HOME=str(work / "home"))
            probe = work / "main.phos"
            for module in groups[lib]:
                name = ":".join(module.relative_to(root).parts)
                probe.write_text(f"import {name}\n\ndef main():\n    print(1)\n", encoding="utf-8")
                for profile in ("dev", "prod"):
                    print(f"{name} [{profile}]", flush=True)
                    subprocess.run([binary, "build", probe, "-p", profile], check=True, env=env)
                    for path in sorted(affected.intersection(files[module])):
                        if re.search(r'^\s*test\s+"', path.read_text(encoding="utf-8"), re.M):
                            subprocess.run([binary, "test", path, "-p", profile], check=True, env=env)

        workers = min(len(groups), os.cpu_count() or 1)
        with ThreadPoolExecutor(max_workers=workers) as pool:
            list(pool.map(run_lib, groups))


def output(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        for key, value in values.items():
            print(f"{key}={value}", file=out)


def matrix(mode, complete, paths=()):
    linux = "ubuntu-latest"
    if complete:
        jobs = [{"os": os_name, "task": "all"}
                for os_name in (linux, "macos-latest", "windows-latest")]
    elif mode == "full":
        jobs = [{"os": linux, "task": "compiler"}]
        jobs.extend({"os": linux, "task": "suite", "index": i, "count": SHARDS}
                    for i in range(SHARDS))
    else:
        jobs = [{"os": linux, "task": mode}]
    if mode == "tests":
        filters = isolated_suites({p for p in paths if p.parent == Path("phos/tests")
                                   and p.suffix == ".rs"})
        if not filters:
            raise ValueError("Missing test modules")
        jobs[0]["filters"] = " ".join(filters)
    return {"include": jobs}


def main(command):
    complete = os.getenv("GITHUB_EVENT_NAME") in {"schedule", "workflow_dispatch"} or (
        os.getenv("GITHUB_EVENT_NAME") == "pull_request" and os.getenv("PR_ACTION") == "closed")
    if command == "plan":
        paths = [] if complete else changes(os.environ.get("BASE_SHA"))
        mode, docs = route(paths)
        print(f"mode={mode}, documentation={docs}")
        output(mode=mode, docs=str(docs).lower(), matrix=json.dumps(matrix(mode, complete, paths)))
    elif command == "docs":
        check_docs()
    elif command == "stdlib":
        paths = changes(os.getenv("BASE_SHA")) if os.getenv("TASK") == "stdlib" else []
        check_stdlib(Path("stdlib"), paths)
    else:
        raise SystemExit(f"unknown CI command {command}")


if __name__ == "__main__":
    main(sys.argv[1])
