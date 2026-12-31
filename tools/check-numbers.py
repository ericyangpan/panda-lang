"""Check fixed-point arithmetic and integer functions against Python fractions and math."""

import argparse
from fractions import Fraction
import math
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


def power(base, exponent):
    if abs(base) == 1:
        return str(base if exponent % 2 else 1)
    if exponent < 0:
        return "DivisionByZero" if base == 0 else "InexactDivision"
    # For |base| >= 2, even the smallest magnitude at 64 is too large.
    # Keep Python's exact power bounded for arbitrary signed 64-bit inputs.
    if exponent > 63:
        return "0" if base == 0 else "Overflow"
    return integer(pow(base, exponent))


def expected(a, b, left, right):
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
    yield str((left > 0) - (left < 0))
    yield str(left % 2 == 0).lower()
    yield str(left % 2 == 1).lower()
    yield integer(math.gcd(left, right))
    yield integer(math.lcm(left, right))
    yield power(left, right)
    yield str((left + right) // 2)
    yield str(min(max(0, left), right)) if left <= right else "Bounds"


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
    # Pair two independent boundary grids in one program. Include divisors
    # of Int.min and values on both sides of the square-root overflow edge.
    low, high = -(1 << 63), (1 << 63) - 1
    integers = [low, low + 1, -(1 << 62), -3037000500, -6, -3, -2, -1,
                0, 1, 2, 3, 3037000499, 3037000500, high - 1, high]
    assert len(edges) == len(integers)
    for a, left in zip(edges, integers):
        for b, right in zip(edges, integers):
            yield a, b, left, right
    # Exercise both sides of the last representable power for each sign.
    for base, boundary in [(2, 63), (-2, 64), (3, 40), (-3, 40)]:
        for exponent in range(boundary - 2, boundary + 1):
            yield str(base), str(exponent), base, exponent
    int_rng = random.Random(f"std.math/{seed}")
    for _ in range(count):
        limit = 1 << int_rng.choice([8, 31, 63])
        yield number(), number(), int_rng.randrange(-limit, limit), int_rng.randrange(-limit, limit)


def program(pairs):
    yield "use std.math\n\nfn sample(_ x: Decimal, _ y: Decimal, _ left: Int, _ right: Int)\n  uses Console\n"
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
  do print(math.sign(left))
  do print(math.even?(left))
  do print(math.odd?(left))
  match math.gcd(left, right)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
  match math.lcm(left, right)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
  match math.pow(left, right)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
    Err(DivisionByZero) -> do print("DivisionByZero")
    Err(InexactDivision) -> do print("InexactDivision")
  do print(math.midpoint(left, right))
  match math.clamp(0, min: left, max: right)
    Ok(value) -> do print(value)
    Err(Bounds) -> do print("Bounds")

fn main()
  uses Console
"""
    for a, b, left, right in pairs:
        yield f"  do sample({a}d, {b}d, {left}, {right})"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--seed", type=int, default=20261229)
    parser.add_argument("--cases", type=int, default=256)
    args = parser.parse_args()
    if not 0 <= args.cases <= 4096:
        parser.error("--cases must be between 0 and 4096")
    pairs = list(samples(args.seed, args.cases))
    labels = [expr for expr, _ in EXPRESSIONS] + [
        "Float(x)", "compare", "sign", "even?", "odd?", "gcd", "lcm", "pow",
        "midpoint", "clamp"
    ]
    oracle = [v for pair in pairs for v in expected(*pair)]
    runner = Path(__file__).resolve().with_name("run-wasm.mjs")
    with tempfile.TemporaryDirectory() as work:
        code = Path(work, "numbers.panda")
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
