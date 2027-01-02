"""Run against the built CLI via PHOS. Compare exact output to binary-rounded fractions."""
from fractions import Fraction
import os
from pathlib import Path
import random
import subprocess
import sys
import tempfile


def rounded(value, precision):
    if not value:
        return value
    step = Fraction(2) ** (abs(value.numerator).bit_length() - value.denominator.bit_length())
    if abs(value) < step:
        step /= 2
    step /= 2 ** (precision - 1)
    return round(value / step) * step


def verify(directory):
    rng = random.Random(4096)
    lines = ["def main():"]
    expected = []
    for width, p in [(128, 113), (256, 237), (512, 489), (1024, 997), (2048, 2017), (4096, 4061)]:
        for i in range(10):
            a, b = f"a{width}_{i}", f"b{width}_{i}"
            values = []
            for name in (a, b):
                bits = rng.choice([8, 64, p - 1, p, p + 1, p + 63])
                literal = f"{rng.choice(['', '-'])}{rng.getrandbits(bits)}.{rng.getrandbits(110) or 1:035d}"
                lines.append(f"    {name} F{width} := {literal}")
                values.append(rounded(Fraction(literal), p))
            x, y = values
            args = [a, b] + [f"{a} {op} {b}" for op in "+-*/"]
            lines.append("    print(" + ", ".join(args) + ")")
            expected.extend(rounded(v, p) for v in (x, y, x + y, x - y, x * y, x / y))
    (directory / "phos.toml").write_text('name = "floattest"\n')
    source = directory / "main.phos"
    source.write_text("\n".join(lines) + "\n")
    for profile in ("dev", "prod"):
        command = [os.getenv("PHOS", "phos"), "run", source, "-p", profile]
        output = subprocess.check_output(command, text=True,
                                         env={**os.environ, "PHOS_HOME": str(directory / ".home")})
        for i, (text, value) in enumerate(zip(output.split(), expected, strict=True)):
            if Fraction(text) != value:
                raise ValueError(f"{profile} result {i} differs, see {lines[3 * (i // 6) + 1][:80]}")
        print(f"{profile}: {len(expected)} exact matches")


if __name__ == "__main__":
    if hasattr(sys, "set_int_max_str_digits"):
        sys.set_int_max_str_digits(20000)
    with tempfile.TemporaryDirectory() as temp:
        verify(Path(temp))
