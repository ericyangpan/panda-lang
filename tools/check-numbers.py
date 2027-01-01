"""Check fixed-point arithmetic, integer functions and base conversions against Python."""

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
QUOTIENT_ERRORS = ("DivisionByZero", "Overflow")
DIVISIONS = [
    ("left / right", (*QUOTIENT_ERRORS, "InexactDivision")),
    ("left // right", QUOTIENT_ERRORS),
    ("left % right", ("DivisionByZero",)),
    ("math.ceil_div(left, right)", QUOTIENT_ERRORS),
    ("math.round_div_even(left, right)", QUOTIENT_ERRORS),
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


def rounded(x, y, digits):
    if not y:
        return "DivisionByZero"
    scale = 10**digits
    return canonical(Fraction(round(x * scale / y), scale), "InexactDivision")


def rounding_cases():
    for digits in range(35):
        # Include values on both sides of even and odd ties. At the last
        # scale the exact quotient can be too small for Decimal.
        for n in (49, 50, 51, 149, 150, 151, 950):
            for divisor in (100, -100):
                yield digits, f"{n}e-{digits}", str(divisor)
        yield digits, "-1", "0"
        yield digits, str(MAXIMUM), "0.1"
        yield digits, str(MAXIMUM), "2"
        yield digits, str(MAXIMUM - 1), "-2"


def expected(a, b, left, right):
    x, y = Fraction(a), Fraction(b)
    for z in [x + y, x - y, x * y]:
        yield canonical(z, "PrecisionLoss")
    yield canonical(x / y, "InexactDivision") if y else "DivisionByZero"
    for digits in (2, 34):
        yield rounded(x, y, digits)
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
    if right:
        q, r = divmod(left, right)
        yield "InexactDivision" if r else integer(q)
        yield integer(q)
        yield str(r)
        ratio = Fraction(left, right)
        yield integer(math.ceil(ratio))
        yield integer(round(ratio))
    else:
        yield from ["DivisionByZero"] * len(DIVISIONS)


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


def radix_cases():
    low, high = -(1 << 63), (1 << 63) - 1
    for base in range(2, 37):
        for n in (low - 1, low, -base, 0, base - 1, 2**53 + 1, high, high + 1):
            digits, magnitude = "", abs(n)
            while magnitude:
                magnitude, digit = divmod(magnitude, base)
                digits = "0123456789abcdefghijklmnopqrstuvwxyz"[digit] + digits
            digits = digits or "0"
            token = ("-" if n < 0 else "+") + "00" + digits.upper()
            yield base, token, ("-" if n < 0 else "") + digits


def show(expression, errors):
    yield f"  match {expression}"
    yield "    Ok(n) -> do print(n)"
    for error in errors:
        yield f'    Err({error}) -> do print("{error}")'


def program(pairs, rounding, radices):
    yield "use std.math\nuse std.text\n\nfn sample(_ x: Decimal, _ y: Decimal, _ left: Int, _ right: Int)\n  uses Console\n"
    for expression, errors in EXPRESSIONS:
        yield from show(expression, errors)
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
    Err(Bounds) -> do print("Bounds")"""
    for expression, errors in DIVISIONS:
        yield from show(expression, errors)
    # Panda requires a literal rounding scale, and scale zero has a
    # narrower failure set because its result cannot have a fraction.
    for digits in sorted({digits for digits, _, _ in rounding}):
        yield f"\nfn scale_{digits}(_ x: Decimal, _ y: Decimal)\n  uses Console\n"
        errors = (*QUOTIENT_ERRORS, "InexactDivision") if digits else QUOTIENT_ERRORS
        yield from show(f"x.divide(y, scale: {digits}, rounding: HalfEven)", errors)
    yield """
fn convert(_ base: Int, _ token: String)
  fails text.TextError
  uses Console

  match text.parse_int_radix(token, base: base)
    Ok(n) ->
      do print(n)
      do print(try text.from_int_radix(n, base: base))
    Err(text.TextError) -> do print("TextError")

fn main()
  fails text.TextError
  uses Console
"""
    for a, b, left, right in pairs:
        yield f"  do sample({a}d, {b}d, {left}, {right})"
    for digits, a, b in rounding:
        yield f"  do scale_{digits}({a}d, {b}d)"
    for base, token, _ in radices:
        yield f'  try do convert({base}, "{token}")'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--seed", type=int, default=20261229)
    parser.add_argument("--cases", type=int, default=256)
    parser.add_argument("--replay", type=int, help="run only the zero-based input reported on failure")
    args = parser.parse_args()
    if not 0 <= args.cases <= 4096:
        parser.error("--cases must be between 0 and 4096")
    pairs = list(samples(args.seed, args.cases))
    rounding = list(rounding_cases())
    radices = list(radix_cases())
    groups = (pairs, rounding, radices)
    if args.replay is not None:
        count = sum(map(len, groups))
        if not 0 <= args.replay < count:
            parser.error(f"--replay must be between 0 and {count - 1}")
        start = 0
        for group in groups:
            end = start + len(group)
            group[:] = [group[args.replay - start]] if start <= args.replay < end else []
            start = end
    labels = [expr for expr, _ in EXPRESSIONS] + [
        "Float(x)", "compare", "sign", "even?", "odd?", "gcd", "lcm", "pow",
        "midpoint", "clamp"
    ] + [expr for expr, _ in DIVISIONS]
    checks = [(case, labels[i], pair, v) for case, pair in enumerate(pairs)
              for i, v in enumerate(expected(*pair))]
    for case, (digits, a, b) in enumerate(rounding, len(pairs)):
        reference = rounded(Fraction(a), Fraction(b), digits)
        checks.append((case, f"divide scale {digits}", (a, b), reference))
    for case, (base, token, formatted) in enumerate(radices, len(pairs) + len(rounding)):
        value = int(token, base)
        fits = -(1 << 63) <= value < (1 << 63)
        checks.append((case, "parse_int_radix", (token, base), str(value) if fits else "TextError"))
        if fits:
            checks.append((case, "from_int_radix", (value, base), formatted))
    oracle = ("\n".join(v for _, _, _, v in checks) + "\n").encode()
    runner = Path(__file__).resolve().with_name("run-wasm.mjs")
    with tempfile.TemporaryDirectory() as work:
        code = Path(work, "numbers.panda")
        code.write_text("\n".join(program(pairs, rounding, radices)) + "\n", encoding="utf-8")
        wasm = code.with_suffix(".wasm")
        native = code.with_suffix(".exe")
        for target, path in [("wasm", wasm), ("native", native)]:
            subprocess.run([args.panda, "build", code, "--target", target, "-o", path], check=True)
        for cmd in [[args.panda, "run", code], ["node", runner, wasm], [native]]:
            result = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            if result.returncode or result.stderr:
                raise SystemExit(f"{cmd[0]} failed, {result.stderr.decode()}")
            if result.stdout != oracle:
                lines = result.stdout.decode().splitlines()
                for i, (case, name, inputs, reference) in enumerate(checks):
                    actual = lines[i] if i < len(lines) else "<missing>"
                    if actual != reference:
                        index = args.replay if args.replay is not None else case
                        raise SystemExit(
                            f"{cmd[0]} {name} {inputs} expected {reference}, got {actual}\n"
                            f"--seed {args.seed} --cases {args.cases} --replay {index}"
                        )
                raise SystemExit(f"{cmd[0]} unexpected line endings or length {len(lines)}")
            print(f"{cmd[0]} passed {len(checks)} checks, seed {args.seed}")


if __name__ == "__main__":
    main()
