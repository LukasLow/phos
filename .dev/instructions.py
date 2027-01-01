#!/usr/bin/env python3
"""Show optimized machine instructions for a standalone Phos, Rust or Go program.

    python3 .dev/instructions.py main.phos
    python3 .dev/instructions.py main.rs --symbol main
    python3 .dev/instructions.py main.go --all
    python3 .dev/instructions.py - <<'EOF'
    def main():
        print(42)
    EOF

Use PHOS to select the compiler and OBJDUMP to select the disassembler.
The program is built but never run. Use trusted build inputs only.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


SUFFIXES = {"phos": ".phos", "rust": ".rs", "go": ".go"}


def compile_program(lang, source, output):
    if lang == "phos":
        local = Path(__file__).resolve().parents[1] / "phos/target/debug/phos"
        compiler = os.environ.get("PHOS") or (str(local) if local.is_file() else "phos")
        cmd = [compiler, "build", source, "-p", "prod", "-o", output]
    elif lang == "rust":
        cmd = ["rustc", "--edition=2024", "-O", source, "-o", output]
    else:
        cmd = ["go", "build", "-o", output, source]
    subprocess.run(cmd, check=True, stdout=sys.stderr)


def show(binary, symbol):
    tool = os.environ.get("OBJDUMP") or shutil.which("llvm-objdump") or "objdump"
    if symbol is None:
        subprocess.run([tool, "-d", "-C", binary], check=True)
        return
    found = active = False
    with subprocess.Popen([tool, "-d", "-C", binary], stdout=subprocess.PIPE,
                          text=True, errors="replace") as proc:
        for line in proc.stdout:
            label = re.match(r"^\s*[0-9a-fA-F]+ <(.+)>:$", line)
            if label:
                name = re.sub(r"::h[0-9a-f]{16}$", "", label[1]).removeprefix("_")
                active = name == symbol or name.endswith(("::" + symbol, "." + symbol))
                found |= active
            if active:
                sys.stdout.write(line)
        if proc.wait():
            raise SystemExit(proc.returncode)
    if not found:
        raise SystemExit(f"Symbol {symbol!r} fehlt. Inlining möglich. Aufrufer oder --all prüfen.")


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("file", help="Programmdatei oder - für stdin")
    parser.add_argument("--lang", choices=SUFFIXES, help="Sprache für stdin (Standard phos)")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--symbol", default="main", help="Funktionsname (Standard main)")
    group.add_argument("--all", action="store_true", help="gesamtes Programm")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="phos-inspect-") as directory:
        root = Path(directory)
        if args.file == "-":
            lang = args.lang or "phos"
            source = root / ("main" + SUFFIXES[lang])
            source.write_bytes(sys.stdin.buffer.read())
            if lang == "phos":
                (root / "phos.toml").write_text('name = "inspect"\n', encoding="utf-8")
        else:
            if args.lang:
                parser.error("--lang ist nur für stdin vorgesehen")
            source = Path(args.file).resolve()
            if not source.is_file():
                parser.error(f"Datei fehlt: {source}")
            lang = next((k for k, v in SUFFIXES.items() if v == source.suffix), None)
            if not lang:
                parser.error("Erwartet .phos, .rs oder .go")
        binary = root / "program"
        compile_program(lang, source, binary)
        if lang == "go" and args.symbol == "main":
            args.symbol = "main.main"
        show(binary, None if args.all else args.symbol)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    except OSError as error:
        sys.exit(str(error))
