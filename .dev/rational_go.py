"""Compare a Phos Rational accumulator with Go math/big. Set PHOS to the CLI."""
import os
from fractions import Fraction
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time


def compare(directory):
    count = 500_000
    expected = str(count * (Fraction(1, 3) + Fraction(1, 7)))
    (directory / "phos.toml").write_text('name = "rattest"\n')
    (directory / "add.phos").write_text(f"""def main():
    total Rational := 0
    third Rational := 1 / 3
    seventh Rational := 1 / 7
    for _ in 0..{count}:
        total += third
        total += seventh
    print(total)
""")
    (directory / "add.go").write_text(f"""package main
import (
    "math/big"
    "fmt"
)
func main() {{
    total := new(big.Rat)
    third, seventh := big.NewRat(1, 3), big.NewRat(1, 7)
    for i := 0; i < {count}; i++ {{
        total.Add(total, third)
        total.Add(total, seventh)
    }}
    fmt.Println(total.RatString())
}}
""")
    cli = os.getenv("PHOS", "phos")
    if os.sep in cli:
        cli = str(Path(cli).resolve())
    phos = directory / "phosbench"
    go = directory / "gobench"
    subprocess.run([cli, "build", "add.phos", "-p", "prod", "-o", phos],
                   cwd=directory, check=True, env={**os.environ, "PHOS_HOME": str(directory / ".home")})
    subprocess.run(["go", "build", "-o", go, "add.go"], cwd=directory, check=True)
    samples = {go: [], phos: []}
    # Alternate order, discard the first pair and exclude compilation.
    for index in range(10):
        for binary in ((go, phos) if index % 2 == 0 else (phos, go)):
            start = time.perf_counter()
            result = subprocess.check_output([binary], text=True)
            elapsed = time.perf_counter() - start
            if result.strip() != expected:
                raise ValueError(f"{binary.name} produced {result!r}")
            if index:
                samples[binary].append(elapsed * 1000)
    for binary, times in samples.items():
        print(f"{binary.name} median including startup {median(times):.2f} ms, "
              f"range {min(times):.2f}–{max(times):.2f} ms")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        compare(Path(temp).resolve())
