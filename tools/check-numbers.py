"""Check signed and fixed-point arithmetic with an independent rational oracle."""

import argparse
from fractions import Fraction
from pathlib import Path
import random
import subprocess
import tempfile


MAXIMUM = 10**34 - 1
EXPRESSIONS = [
    ("x + y", ("Overflow", "PrecisionLoss")),
    ("x - y", ("Overflow", "PrecisionLoss")),
    ("x * y", ("Overflow", "PrecisionLoss")),
    ("x / y", ("Overflow", "DivisionByZero", "InexactDivision")),
    ("x.divide(y, scale: 2, rounding: HalfEven)", ("Overflow", "DivisionByZero", "InexactDivision")),
    ("x.divide(y, scale: 34, rounding: HalfEven)", ("Overflow", "DivisionByZero", "InexactDivision")),
    ("Int(x)", ("Overflow", "PrecisionLoss")),
    ("Int(x, rounding: HalfEven)", ("Overflow",)),
]


def canonical(x, failure):
    if abs(x) > MAXIMUM:
        return "Overflow"
    for digits in range(35):
        if x.denominator == 1:
            if abs(x) > MAXIMUM:
                break
            parts = str(abs(x.numerator)).zfill(digits + 1)
            return ("-" if x < 0 else "") + (
                parts[:-digits] + "." + parts[-digits:] if digits else parts
            )
        x *= 10
    return failure


def integer(x):
    if not -(1 << 63) <= x <= (1 << 63) - 1:
        return "Overflow"
    return str(x) if x.denominator == 1 else "PrecisionLoss"


def expected(a, b):
    x, y = Fraction(a), Fraction(b)
    for z in [x + y, x - y, x * y]:
        yield canonical(z, "PrecisionLoss")
    if y:
        yield canonical(x / y, "InexactDivision")
        for digits in [2, 34]:
            scale = 10**digits
            yield canonical(Fraction(round(x * scale / y), scale), "InexactDivision")
    else:
        yield from ["DivisionByZero"] * 3
    yield integer(x)
    yield integer(Fraction(round(x)))
    yield "exact" if Fraction(float(x)) == x else "PrecisionLoss"
    yield "lt" if x < y else "eq" if x == y else "gt"


def samples(seed, count):
    rng = random.Random(seed)

    def number():
        limit = 10 ** rng.randint(1, 34)
        n = rng.randrange(1 - limit, limit)
        if rng.randrange(4) == 0:
            n = rng.choice([0, 1, -1, 2, -2, 5, -5, MAXIMUM, -MAXIMUM])
        return f"{n}e-{rng.randrange(35)}"

    edges = [
        "0", "1", "-1", "3", "-8", "0.1", "-0.125", "1e-34", "-1e33",
        str(2**53 + 1), str(-(2**63)), str(2**63 - 1),
        "9223372036854775807.1", "-9223372036854775808.5", str(MAXIMUM), str(-MAXIMUM),
    ]
    for a in edges:
        for b in edges:
            yield a, b
    for _ in range(count):
        yield number(), number()


def program(pairs):
    yield "fn sample(_ x: Decimal, _ y: Decimal)\n  uses Console\n"
    for expression, errors in EXPRESSIONS:
        yield f"  match {expression}"
        yield "    Ok(n) -> do print(n)"
        for error in errors:
            yield f'    Err({error}) -> do print("{error}")'
    yield """  match Float(x)
    Ok(_) -> do print("exact")
    Err(PrecisionLoss) -> do print("PrecisionLoss")
  if x < y
    do print("lt")
  else
    if x == y
      do print("eq")
    else
      do print("gt")

fn main()
  uses Console
"""
    for a, b in pairs:
        yield f"  do sample({a}d, {b}d)"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--seed", type=int, default=20261229)
    parser.add_argument("--cases", type=int, default=256)
    args = parser.parse_args()
    if not 0 <= args.cases <= 4096:
        parser.error("--cases must be between 0 and 4096")
    pairs = list(samples(args.seed, args.cases))
    labels = [expr for expr, _ in EXPRESSIONS] + ["Float(x)", "compare"]
    oracle = [v for pair in pairs for v in expected(*pair)]
    runner = Path(__file__).resolve().with_name("run-wasm.mjs")
    with tempfile.TemporaryDirectory() as work:
        code = Path(work, "numbers.pnd")
        code.write_text("\n".join(program(pairs)) + "\n", encoding="utf-8")
        wasm = code.with_suffix(".wasm")
        native = code.with_suffix(".exe")
        for target, path in [("wasm", wasm), ("native", native)]:
            subprocess.run([args.panda, "build", code, "--target", target, "-o", path], check=True)
        for cmd in [[args.panda, "run", code], ["node", runner, wasm], [native]]:
            result = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            if result.returncode or result.stderr:
                raise SystemExit(f"{cmd[0]} failed, {result.stderr.decode()}")
            if result.stdout != ("\n".join(oracle) + "\n").encode():
                lines = result.stdout.decode().splitlines()
                for i, (actual, reference) in enumerate(zip(lines, oracle)):
                    if actual != reference:
                        n, op = divmod(i, len(labels))
                        raise SystemExit(
                            f"{cmd[0]} {labels[op]} {pairs[n]} expected {reference}, got {actual}"
                        )
                raise SystemExit(f"{cmd[0]} unexpected line endings or length {len(lines)}")
            print(f"{cmd[0]} passed {len(oracle)} checks, seed {args.seed}")


if __name__ == "__main__":
    main()
