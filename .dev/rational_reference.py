"""Check the Phos CLI against exact fractions. Set PHOS to the binary path."""
from fractions import Fraction
import os
from pathlib import Path
import random
import subprocess
import tempfile


def literal(rng, index):
    bits = rng.choice([8, 63, 64, 65, 127, 128, 129, 256, 320])
    numerator = rng.getrandbits(bits) or 1
    if rng.randrange(2):
        numerator = -numerator
    if index % 4 == 0:
        text = f"{numerator}.{rng.getrandbits(110):035d}"
        return text, Fraction(text)
    denominator = rng.getrandbits(bits) or 1
    if rng.randrange(2):
        denominator = -denominator
    return f"{numerator} / {denominator}", Fraction(numerator, denominator)


def verify(directory):
    rng = random.Random(827)
    lines = ["def main():", "    total Rational := 0"]
    expected = []
    total = Fraction()
    for index in range(40):
        a, x = literal(rng, index)
        b, y = literal(rng, index + 1)
        left, right = f"left{index}", f"right{index}"
        lines.extend([f"    {left} Rational := {a}", f"    {right} Rational := {b}"])
        args = [left, right] + [f"{left} {op} {right}" for op in "+-*/"]
        args.extend([f"{left} < {right}", f"{left} == {right}"])
        lines.append("    print(" + ", ".join(args) + ")")
        expected.extend(str(v).lower() for v in (x, y, x + y, x - y, x * y, x / y, x < y, x == y))
        lines.append(f"    total += {index} / {index + 1}")
        total += Fraction(index, index + 1)
    lines.append("    print(total)")
    expected.append(str(total))
    (directory / "phos.toml").write_text('name = "rationaltest"\n')
    source = directory / "main.phos"
    source.write_text("\n".join(lines) + "\n")
    for profile in ("dev", "prod"):
        command = [os.getenv("PHOS", "phos"), "run", source, "-p", profile]
        output = subprocess.check_output(command, text=True,
                                         env={**os.environ, "PHOS_HOME": str(directory / ".home")})
        for index, (text, value) in enumerate(zip(output.split(), expected, strict=True)):
            if text != value:
                raise ValueError(f"{profile} result {index} yielded {text}, expected {value}")
        print(f"{profile}: {len(expected)} exact matches")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        verify(Path(temp))
