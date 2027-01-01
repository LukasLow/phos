"""Check BigFloat results against exact fractions. Set PHOS to the CLI."""
from fractions import Fraction
import os
from pathlib import Path
import random
import subprocess
import tempfile


def rounded(value):
    """Round the exact ratio to the nearest 128-bit binary value, ties to even."""
    if not value:
        return Fraction(0)
    unit = Fraction(2) ** (value.numerator.bit_length() - value.denominator.bit_length())
    if abs(value) < unit:
        unit /= 2
    unit /= 2**127
    return round(value / unit) * unit


def literal(generator):
    digits = str(generator.randrange(10**55, 10**56))
    point = generator.choice([1, 25, 55, 0, -12, -75, -400, 400])
    lead = digits[:point].ljust(point, "0") if point > 0 else "0"
    tail = "0" * max(0, -point) + digits[max(0, point):]
    return generator.choice(["", "-"]) + lead + "." + (tail or "0")


def verify(directory):
    generator = random.Random(855)
    lines = ["def main():"]
    values = []
    for index in range(32):
        a, b = literal(generator), literal(generator)
        x, y = rounded(Fraction(a)), rounded(Fraction(b))
        left, right = f"left{index}", f"right{index}"
        lines.extend([f"    {left} BigFloat := {a}", f"    {right} BigFloat := {b}"])
        args = [left, right] + [f"{left} {op} {right}" for op in "+-*/"]
        lines.append("    print(" + ", ".join(args) + ")")
        values.extend(map(rounded, [x, y, x + y, x - y, x * y, x / y]))
    (directory / "phos.toml").write_text('name = "floattest"\n')
    source = directory / "main.phos"
    source.write_text("\n".join(lines) + "\n")
    for profile in ("dev", "prod"):
        command = [os.getenv("PHOS", "phos"), "run", source, "-p", profile]
        output = subprocess.check_output(command, text=True,
                                         env={**os.environ, "PHOS_HOME": str(directory / ".home")})
        for index, (text, expected) in enumerate(zip(output.split(), values, strict=True)):
            if Fraction(text) != expected:
                raise ValueError(f"{profile} result {index} yielded {text}, expected {expected}")
        print(profile, len(values), "matched")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        verify(Path(temp).resolve())
