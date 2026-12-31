"""Partition the compiled Linux integration suite by exact libtest name."""
from pathlib import Path
import subprocess
import sys


def partition(listing, index, count):
    names = sorted(line.removesuffix(": test") for line in listing.splitlines()
                   if line.endswith(": test"))
    if not 0 <= index < count or len(names) < count or len(names) != len(set(names)):
        raise ValueError("invalid or empty test partition")
    return names[index::count]


def run(index, count):
    cargo = ["cargo", "test", "--locked", "--test", "suite", "--"]
    cwd = Path("phos")
    listing = subprocess.check_output([*cargo, "--list"], cwd=cwd, text=True)
    names = partition(listing, index, count)
    print(f"Suite {index + 1}/{count}: {len(names)} tests", flush=True)
    subprocess.run([*cargo, "--include-ignored", "--exact", *names], cwd=cwd, check=True)


if __name__ == "__main__":
    run(int(sys.argv[1]), int(sys.argv[2]))
