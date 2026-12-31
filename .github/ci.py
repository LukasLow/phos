"""Route CI by tracked paths. Run with Python 3.11+ from the repo root."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib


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


def route(paths):
    if not paths:
        return "full", True
    docs = [
        p for p in paths
        if p.suffix.lower() == ".md" or p.parts[0] in {".spec", "docs", ".changes", ".changie.yaml"}
    ]
    code = set(paths) - set(docs)
    if not code:
        return "docs", True
    if all(p.parts[0] == "stdlib" for p in code):
        return "stdlib", bool(docs)
    return "full", True


def check_docs():
    for name in git("ls-files", "-z", "*.md", ".spec/**/*.toml").split(b"\0"):
        if not name:
            continue
        path = Path(os.fsdecode(name))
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
            yield from re.findall(r"(?<!\S)\w+(?::\w+)+(?=\s|$)", line)


def selected(root, files, changes):
    if not changes:
        return set(files)
    affected = set()
    for path in changes:
        if not path.is_relative_to(root) or path.suffix.lower() == ".md":
            continue
        if path.suffix == ".phos" and path.with_suffix("") in files:
            affected.add(path.with_suffix(""))
            continue
        module = next((p for p in path.parents if p in files), None)
        if module is None:  # removed module, shared metadata or layout change
            return set(files)
        affected.add(module)
    reverse = {}
    for module, sources in files.items():
        for path in sources:
            for target in imports(path.read_text(encoding="utf-8")):
                reverse.setdefault(root.joinpath(*target.split(":")), set()).add(module)
    pending = list(affected)
    while pending:
        for dependent in reverse.get(pending.pop(), set()) - affected:
            affected.add(dependent)
            pending.append(dependent)
    return affected


def check_stdlib(binary, root, paths):
    files = packages(root)
    targets = sorted(selected(root, files, paths))
    print("Selected modules:", [str(p) for p in targets], flush=True)
    env = dict(os.environ, PHOS_STDLIB=str(root.resolve()))
    with tempfile.TemporaryDirectory() as tmp:
        probe = Path(tmp) / "main.phos"
        for module in targets:
            name = ":".join(module.relative_to(root).parts)
            probe.write_text(f"import {name}\n\ndef main():\n    print(1)\n", encoding="utf-8")
            for profile in ("dev", "prod"):
                print(f"{name} [{profile}]", flush=True)
                subprocess.run([binary, "build", probe, "-p", profile], check=True, env=env)
                # Select exact files, so testing a parent never runs child modules.
                for path in files[module]:
                    if re.search(r'^\s*test\s+"', path.read_text(encoding="utf-8"), re.M):
                        subprocess.run([binary, "test", path, "-p", profile], check=True, env=env)


def output(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        for key, value in values.items():
            print(f"{key}={value}", file=out)


def main(command):
    tmp = Path(os.environ["RUNNER_TEMP"])
    compiler = tmp / "phos-ci" / ("phos.exe" if os.name == "nt" else "phos")
    plan = tmp / "phos-plan.json"
    if command == "plan":
        paths = changes(os.environ.get("BASE_SHA"))
        mode, docs = route(paths)
        print(f"mode={mode}, documentation={docs}")
        plan.write_text(json.dumps(list(map(str, paths)) if mode == "stdlib" else []))
        output(mode=mode, docs=str(docs).lower())
    elif command == "docs":
        check_docs()
    elif command == "compiler-key":
        # Hash paths and Git blob IDs, not just file contents or the PR SHA.
        tree = git("ls-tree", "-r", "-z", "HEAD", "--", "phos/src", "phos/build",
                   "phos/build.rs", "phos/Cargo.toml", "phos/Cargo.lock", "phos/.cargo",
                   ".cargo", "rust-toolchain.toml", ".github/ci.py")
        rust = subprocess.check_output(["rustc", "-Vv"])
        output(key=hashlib.sha256(tree + rust).hexdigest())
    elif command == "build":
        env = dict(os.environ, PHOS_BUNDLE_DIR=str(tmp / "no-bundle"))
        subprocess.run(["cargo", "build", "--locked", "--bin", "phos"], cwd="phos", env=env, check=True)
        compiler.parent.mkdir(exist_ok=True)
        shutil.copy2(Path("phos/target/debug") / compiler.name, compiler)
    elif command == "stdlib":
        check_stdlib(compiler, Path("stdlib"), [Path(p) for p in json.loads(plan.read_text())])
    else:
        raise ValueError(command)


if __name__ == "__main__":
    main(sys.argv[1])
