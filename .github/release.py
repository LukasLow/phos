"""Validate the release PR and package the native CLI without publishing it."""
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tomllib
import zipfile


def version(manifest):
    return tomllib.loads(manifest)["package"]["version"]


def validate(branch, previous, current):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", current) or branch != f"release/v{current}":
        raise ValueError("Expected release/vX.Y.Z matching phos/Cargo.toml")
    if tuple(map(int, current.split("."))) <= tuple(map(int, previous.split("."))):
        raise ValueError("Release must increase the version")
    return "v" + current


def package(current):
    system = platform.system().lower()
    arch = platform.machine().lower().replace("amd64", "x86_64").replace("arm64", "aarch64")
    binary = Path("phos/target/release") / ("phos.exe" if system == "windows" else "phos")
    identity = subprocess.check_output([binary, "--version"], text=True).strip()
    if identity != f"phos {current}+git.{os.environ['GITHUB_SHA'][:12]}":
        raise ValueError(f"Unexpected build identity: {identity}")
    target = Path("dist")
    target.mkdir(exist_ok=True)
    with zipfile.ZipFile(target / f"phos-v{current}-{system}-{arch}.zip", "x",
                         compression=zipfile.ZIP_DEFLATED) as archive:
        archive.write(binary, binary.name)
        archive.write("LICENSE")
        archive.write("README.md")


if __name__ == "__main__":
    current = version(Path("phos/Cargo.toml").read_text(encoding="utf-8"))
    if sys.argv[1] == "package":
        package(current)
    elif sys.argv[1] == "validate":
        base = os.environ["BASE_SHA"]
        if base == os.environ.get("GITHUB_SHA"):
            base = "HEAD^1"
        previous = subprocess.check_output(["git", "show", base + ":phos/Cargo.toml"], text=True)
        print(validate(os.environ["RELEASE_BRANCH"], version(previous), current))
    else:
        raise SystemExit("Expected validate or package")
