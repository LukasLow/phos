"""Compare BigInt or BigFloat (--float) with Go math/big. Set PHOS to the CLI."""
import argparse
from fractions import Fraction
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time


def compare(directory, floating):
    kind = "BigFloat" if floating else "BigInt"
    step = "12345678901234567890.125" if floating else str((1 << 256) - 1)
    count = 200_000 if floating else 2_000_000
    expected = str(1 + Fraction(step) * count)
    init = "new(big.Float).SetPrec(128)" if floating else "new(big.Int)"
    radix = "" if floating else ", 10"
    output = "total.Text('f', 0)" if floating else "total"
    (directory / "phos.toml").write_text('name = "bigtest"\n')
    (directory / "add.phos").write_text(f"""def main():
    total {kind} := 1
    step {kind} := {step}
    for _ in 0..{count}:
        total += step
    print(total)
""")
    (directory / "add.go").write_text(f"""package main
import (
    "math/big"
    "fmt"
)
func main() {{
    total := {init}.SetInt64(1)
    step, _ := {init}.SetString("{step}"{radix})
    for i := 0; i < {count}; i++ {{
        total.Add(total, step)
    }}
    fmt.Println({output})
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
        print(f"{binary.name} median including startup {median(times):.2f} ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--float", action="store_true")
    with tempfile.TemporaryDirectory() as temp:
        compare(Path(temp).resolve(), parser.parse_args().float)
