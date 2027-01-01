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
PLATFORMS = ["ubuntu-latest", "macos-latest", "windows-latest"]
EXECUTABLE = "phos.exe" if os.name == "nt" else "phos"


def git(*args):
    return subprocess.check_output(["git", *args])


def changes(base):
    # PR checkout is the synthetic merge commit. Compare it to the PR base.
    # A missing baseline (first push, force push, manual/nightly run) means full.
    if not base or not re.fullmatch(r"[a-f0-9]{40,64}", base) or not base.strip("0"):
        return []
    if subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"]).returncode:
        return []
    data = git("diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--")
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


def is_doc(path):
    return path.suffix.lower() == ".md" or path.parts[0] in {".spec", "docs", ".changes", ".changie.yaml"}


def route(paths):
    if not paths:
        return "full", True
    docs = [p for p in paths if is_doc(p)]
    code = set(paths) - set(docs)
    if not code:
        return "docs", True
    if all(p.parts[0] == "stdlib" for p in code):
        return "stdlib", bool(docs)
    if isolated_suites({p for p in code if p.parts[0] != "stdlib"}):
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


def packages(root, lib=None):
    folder = root / lib if lib else root
    sources = {p for p in folder.rglob("*.phos")
               if not any(s.startswith(".") for s in p.relative_to(root).parts)}
    if lib and (single := root / f"{lib}.phos").is_file():
        sources.add(single)
    # A nested entry in _internal is still part of the owning public module.
    entries = {p.parent for p in sources if p.name == "__init__.phos"}
    public = {p for p in sources if "_internal" not in p.relative_to(root).with_suffix("").parts}
    modules = {p.parent for p in public if p.name == "__init__.phos"}
    singles = {p.with_suffix(""): p for p in public
               if p.parent not in modules and p.name != "__init__.phos"}
    conflict = {m for m in entries if m.with_suffix(".phos") in sources}
    if conflict:
        raise ValueError(f"{min(conflict)}: ambiguous file and folder module")
    for module in modules.union(singles):
        parts = module.relative_to(root).parts
        if not parts or parts in {("core",), ("build",)} or any(
                "__" in s or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", s) for s in parts):
            raise ValueError(f"{module}: invalid or reserved stdlib module path")
    files = {m: [] for m in sorted(modules)}
    files.update({stem: [singles[stem]] for stem in sorted(singles)})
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
        if re.fullmatch(r"(?:import|include)\s*:", line):
            block = indent
        elif block is not None or re.match(r"(?:from|import|include)\s", line):
            line = re.sub(r"\s*:\s*", ":", line)
            if line.split()[0] == "from":
                yield line.split()[1]
                continue
            targets = re.sub(r"^(?:import|include)\s+", "", line)
            targets = re.sub(r"\s+as\s+\w+", "", targets)
            yield from targets.split()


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
        if re.search(r'\b(?:embed|template)\b|(?:import|from|include)\s+"', text):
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


def library_shards(root, paths):
    """Compute reverse dependencies once, before partitioning by library."""
    files = packages(root)
    affected = affected_files(root, files, paths)
    groups = {}
    for module, sources in files.items():
        lib = module.relative_to(root).parts[0]
        groups.setdefault(lib, set()).update(sources)

    shards = []
    for lib, sources in sorted(groups.items()):
        selected = sources & affected
        if selected:
            shard = {"lib": lib}
            # Partial lists are relative to the shard directory. A top-level
            # file lives beside it, so run its entire shard when it changes.
            if selected != sources and root / f"{lib}.phos" not in selected:
                shard["files"] = sorted(p.relative_to(root / lib).as_posix() for p in selected)
            shards.append(shard)
    return shards


def stdlib_selection(root, paths):
    """None skips the stdlib, an empty list selects all, other lists seed the graph."""
    # CLI and Rust test changes have their own checks. Compiler, build
    # infrastructure and unknown shared inputs can affect every library.
    if not paths:
        return []
    selected = []
    for path in paths:
        if is_doc(path):
            continue
        if path.is_relative_to(root):
            selected.append(path)
        elif not (path.is_relative_to("phos/src/cli") or path.is_relative_to("phos/tests")):
            return []
    return selected or None


def stdlib_matrix(root, paths, complete):
    selected = [] if complete else stdlib_selection(root, paths)
    shards = library_shards(root, selected) if selected is not None else []
    if not shards:
        return None
    return {"os": PLATFORMS if complete else PLATFORMS[:1], "shard": shards}


def run_library(root, shard, binary):
    lib = shard["lib"]
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", lib):
        raise ValueError("Invalid stdlib shard")
    files = packages(root, lib)
    sources = {p for group in files.values() for p in group}
    selected = ({root / lib / name for name in shard["files"]}
                if "files" in shard else sources)
    if not selected or not selected <= sources:
        raise ValueError(f"{lib}: invalid or empty stdlib selection")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        env = dict(os.environ, PHOS_STDLIB=str(root.resolve()), PHOS_HOME=str(work / "home"))
        probe = work / "main.phos"
        for module, group in files.items():
            targets = sorted(selected.intersection(group))
            if not targets:
                continue
            name = ":".join(module.relative_to(root).parts)
            probe.write_text(f"import {name}\n\ndef main():\n    print(1)\n", encoding="utf-8")
            tests = [p for p in targets if re.search(r'^\s*test\s+"', p.read_text(encoding="utf-8"), re.M)]
            for profile in ("dev", "prod"):
                print(f"{name} [{profile}]", flush=True)
                subprocess.run([binary, "build", probe, "-p", profile], check=True, env=env)
                for path in tests:
                    subprocess.run([binary, "test", path, "-p", profile], check=True, env=env)


def check_stdlib(root, paths):
    """Local make test shares one build across the same groups as CI."""
    shards = library_shards(root, paths)
    if not shards:
        return
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, PHOS_BUNDLE_DIR=str(Path(tmp) / "no-bundle"))
        subprocess.run(["cargo", "build", "--locked", "--bin", "phos"],
                       cwd="phos", env=env, check=True)
    binary = Path("phos/target/debug", EXECUTABLE).resolve()
    with ThreadPoolExecutor(max_workers=min(len(shards), os.cpu_count() or 1)) as pool:
        list(pool.map(lambda shard: run_library(root, shard, binary), shards))


def output(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        for key, value in values.items():
            print(f"{key}={value}", file=out)


def matrix(mode, complete, paths=()):
    linux = PLATFORMS[0]
    if complete:
        jobs = [{"os": os_name, "task": "all"}
                for os_name in PLATFORMS]
    elif mode == "full":
        jobs = [{"os": linux, "task": "compiler"}]
        jobs.extend({"os": linux, "task": "suite", "index": i, "count": SHARDS}
                    for i in range(SHARDS))
    elif mode == "tests":
        filters = isolated_suites({p for p in paths if p.parent == Path("phos/tests")
                                   and p.suffix == ".rs"})
        if not filters:
            raise ValueError("Missing test modules")
        jobs = [{"os": linux, "task": mode, "filters": " ".join(filters)}]
    else:
        return None
    return {"include": jobs}


def main(command):
    complete = os.getenv("GITHUB_EVENT_NAME") in {"schedule", "workflow_dispatch"} or (
        os.getenv("GITHUB_EVENT_NAME") == "pull_request" and os.getenv("PR_ACTION") == "closed")
    if command == "plan":
        paths = [] if complete else changes(os.environ.get("BASE_SHA"))
        mode, docs = route(paths)
        print(f"mode={mode}, documentation={docs}")
        stdlib = stdlib_matrix(Path("stdlib"), paths, complete)
        print("Stdlib:", stdlib)
        output(mode=mode, docs=str(docs).lower(), stdlib=json.dumps(stdlib),
               matrix=json.dumps(matrix(mode, complete, paths)))
    elif command == "docs":
        check_docs()
    elif command == "stdlib":
        binary = Path(os.environ["RUNNER_TEMP"], "binary-for-stdlibs", EXECUTABLE)
        run_library(Path("stdlib"), json.loads(os.environ["SHARD"]), binary)
    else:
        raise SystemExit(f"unknown CI command {command}")


if __name__ == "__main__":
    main(sys.argv[1])
