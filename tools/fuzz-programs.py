"""Check typed JSON, collection edits, rollback, sorting and standard library calls against Python."""
import argparse
from calendar import monthrange
from collections import Counter
from datetime import date, timedelta
from decimal import Decimal, InvalidOperation
from fractions import Fraction
from hashlib import sha256
import json
import math
import operator
import os
from pathlib import Path
import posixpath
import random
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
LOW, HIGH = -(1 << 63), (1 << 63) - 1
NUMBERS = [LOW, LOW + 1, -9007199254740993, -1, 0, 1, 9007199254740993, HIGH - 1, HIGH]
STRINGS = ["", "alpha", "1", "007", "a.b", "Q\"\\", "🦊", "東京", "é", "e\u0301",
           "\n", "\r\t", "\b\f\u0000", "\ufeff", "a b", "١", "v" * 140]


def wire(value, ascii_only=False):
    return json.dumps(value, ensure_ascii=ascii_only, separators=(",", ":"))


def number(rng):
    return rng.choice(NUMBERS) if rng.randrange(2) else rng.randrange(-1000, 1000)


def ledger(seed, index):
    rng = random.Random(f"ledger/{seed}/{index}")
    changes = []
    history, outcomes = {}, []
    keys = rng.sample(STRINGS, rng.randint(1, 10))
    for _ in range(rng.randint(5, 36)):
        name, delta = rng.choice(keys), number(rng)
        note = rng.choice(STRINGS)
        cancel = rng.randrange(5) == 0
        changes.append(dict(key=name, delta=delta, note=note, cancel=cancel))
        previous = history[name][-1]["total"] if name in history else None
        value = (previous or 0) + delta
        success = not cancel and LOW <= value <= HIGH
        if success:
            history.setdefault(name, []).append(dict(total=value, note=note))
        outcomes.append(dict(committed=success, before=previous, after=value if success else previous))
    return wire(changes, index % 2 == 0), wire(dict(outcomes=outcomes, history=history)), len(changes)


def path(key):
    if len(key.encode()) > 128:
        return "[…]"
    if re.fullmatch("[a-zA-Z_][a-zA-Z_0-9]*", key):
        return "." + key
    return "[" + wire(key) + "]"


def codec(seed, index):
    rng = random.Random(f"wire/{seed}/{index}")
    groups = {}
    for key in rng.sample(STRINGS, rng.randint(1, 12)):
        values = []
        for _ in range(rng.randint(1, 3)):
            values.append(dict(label=rng.choice(STRINGS), count=number(rng),
                               flags=[rng.choice([True, False]) for _ in range(rng.randrange(4))],
                               weight=rng.choice([None, number(rng)])))
        groups[key] = values
    data = dict(groups=groups)
    key = rng.choice(list(groups))
    slot = rng.randrange(len(groups[key]))
    current = groups[key][slot]
    location = "$.groups" + path(key) + f"[{slot}]"
    category = index % 17
    expected = wire(data)
    if category == 0:
        current["count"] = rng.choice([True, LOW - 1, HIGH + 1, 0.125, "17", None])
        expected = location + ".count"
    elif category == 1:
        current["flags"].append(0)
        expected = location + f".flags[{len(current['flags']) - 1}]"
    elif category == 2:
        current["extra"] = 0
        expected = location + ".extra"
    elif category == 3:
        del current["label"]
        expected = location + ".label"
    elif category == 4:
        current["weight"] = None
        expected = wire(data)
        del current["weight"]
    elif category == 5:
        token = wire(key, True)
        text = '{"groups":{' + token + ':[],' + wire(key) + ':[]}}'
        return text, "$.groups" + path(key), 1
    elif category == 6:
        return r'{"groups":{"x":[{"label":"\ud800"}]}}', "$.groups.x[0].label", 1
    elif category == 7:
        return r'{"groups":{},"\u0067roups":{}}', "$.groups", 1
    elif category == 8:
        return wire(data) + "!", "$", 1
    elif category == 9:
        current["label"] = "number-placeholder"
        return wire(data).replace('"number-placeholder"', '123e+'), location + ".label", 1
    elif category == 10:
        value = rng.choice(NUMBERS)
        current["count"] = value
        expected = wire(data)
        current["count"] = "number-placeholder"
        return wire(data).replace('"number-placeholder"', f"{value}.0e0"), expected, 1
    elif category == 11:
        current["count"] = "number-placeholder"
        return wire(data).replace('"number-placeholder"', "01"), location + ".count", 1
    elif category == 12:
        current["flags"] = ["x"]
        expected = location + ".flags[0]"
    return wire(data, index % 2 == 0), expected, 1


def quote_result(document):
    # Keep duplicate members and parse all numeric tokens without binary64 rounding.
    class Members(list):
        pass

    class Invalid(Exception):
        pass

    def checked(value, location, depth):
        if depth > 64:
            raise Invalid(location + " wire")
        if isinstance(value, Members):
            fields = {}
            for key, child in value:
                field = location + path(key)
                if key in fields:
                    raise Invalid(field + " wire")
                fields[key] = checked(child, field, depth + 1)
            return fields
        if isinstance(value, list):
            return [checked(item, location + f"[{i}]", depth + 1) for i, item in enumerate(value)]
        if isinstance(value, str) and re.search(r"[\ud800-\udfff]", value):
            raise Invalid(location + " wire")
        return value

    def exact(value, location, integer=False):
        invalid = Invalid(location + " type")
        if not isinstance(value, Decimal):
            raise invalid
        if not value:
            return "0"
        # Bound the output before formatting an exponent such as 1e2147483648.
        if not -34 <= value.adjusted() < 34:
            raise invalid
        text = format(value, "f")
        if "." in text:
            text = text.rstrip("0").rstrip(".")
        if integer:
            if "." in text or not LOW <= int(text) <= HIGH:
                raise invalid
        elif len(text.partition(".")[2]) > 34 or len(text.replace(".", "").lstrip("-0")) > 34:
            raise invalid
        return text

    def quote(item, location):
        if item is None:
            return "null"
        amount = exact(item.get("amount"), location + ".amount")
        count = exact(item.get("count", Decimal(1)), location + ".count", True)
        rebate = item.get("rebate")
        discount = "null" if rebate is None else exact(rebate, location + ".rebate")
        return f'{{"amount":{amount},"count":{count},"rebate":{discount}}}'

    parsed = json.loads(document, object_pairs_hook=Members, parse_float=Decimal, parse_int=Decimal)
    try:
        groups = checked(parsed, "$", 0)
        result = []
        for key, items in groups.items():
            rows = [quote(item, "$" + path(key) + f"[{i}]") for i, item in enumerate(items)]
            result.append(wire(key) + ":[" + ",".join(rows) + "]")
        return "{" + ",".join(result) + "}"
    except Invalid as error:
        return str(error)


def quotes(seed, index):
    rng = random.Random(f"quotes/{seed}/{index}")
    key = rng.choice(STRINGS + ["é" * 64, "é" * 64 + "x", "a_1", "A1", "a/b"])
    valid = ["-0.00e+2147483648", "1e-34", "1234500e-36", "-9.9887700", "9" * 34,
             "0." + "1" * 34, "100e+31", "9007199254740993.000000000000000001"]
    limits = ["1e-35", "10e33", "9" * 35, "-1e+2147483648", "0." + "1" * 35,
              "true", "null", '"1.0"', "9" * 17 + "." + "1" * 18]
    category = index % 20
    amount = rng.choice(valid)
    count = rng.choice([None, f"{number(rng)}.00E+0", "125e-2", "100e-2", "-0e-2147483649"])
    rebate = rng.choice([None, "null", rng.choice(valid)])
    if category in (2, 3, 4):
        digits = rng.choice([1, 2, 18, 19, 33, 34, 35, 66])
        coefficient = rng.randrange(10 ** (digits - 1), 10 ** digits)
        exponent = rng.choice([-digits, 34 - digits, 35 - digits, -35, -34, -33, 0])
        amount = f"{rng.choice(['', '-'])}{coefficient}00e{exponent - 2:+}"
    elif category == 5:
        amount = rng.choice(limits)
    elif category in (6, 7):
        n = rng.choice([LOW - 1, LOW, HIGH, HIGH + 1, number(rng)])
        count = f"{n * 1000}e-3"
    elif category == 8:
        rebate = rng.choice(limits)
    elif category == 9:
        amount = None
    elif category == 10:
        rebate = r'"\udc00"'
    elif category in (11, 12):
        # The amount field is three steps below the document root.
        depth = 61 if category == 11 else 62
        amount = "[" * depth + "1" + "]" * depth
    elif category == 16:
        amount = rng.choice(["01", "+1.2", "-.7", "1.", "1e-", "1.5e+1.2", "0x7"])
    elif category == 17:
        amount = rng.choice([r'"\q"', r'"\u1ff"', r'"\u10zz"', '"a\x1fb"'])
    elif category == 18:
        key = "🐼" * 32 + rng.choice(["", "x"])
        amount = "false"
    elif category == 19:
        zeros = rng.choice([127, 128, 1024, 4096])
        amount = "123" + "0" * zeros + f"e-{zeros + rng.choice([0, 34, 35])}"
    pairs = [("amount", amount), ("count", count), ("rebate", rebate)]
    fields = [wire(k) + ":" + v for k, v in pairs if v is not None]
    if category == 13:
        fields.append(r'"\u0061mount":42')
    rng.shuffle(fields)
    rows = ["null"] * rng.randrange(5) + ["{" + ",".join(fields) + "}", "null"]
    members = ['"ok":[{"amount":0}]', wire(key, True) + ":[" + ",".join(rows) + "]"]
    if category == 14:
        members.append(wire(key) + ":[]")
    if category == 15:
        members.append(wire(key + "\u0301") + ":[null]")
    document = "{ " + ", ".join(members) + " }"
    if category in (16, 17):
        # A broken token has no parse tree. Check the independent parser's
        # error offset against the single corrupted field in the generated row.
        start = document.index('"amount":' + amount) + len('"amount":')
        try:
            json.loads(document)
        except json.JSONDecodeError as error:
            if not start <= error.pos <= start + len(amount):
                raise
            return document, "$" + path(key) + f"[{len(rows) - 2}].amount wire", 1
        raise AssertionError("invalid quote accepted by Python")
    return document, quote_result(document), 1


def ordering(seed, index):
    rng = random.Random(f"ordering/{seed}/{index}")
    size = rng.choice([0, 1, 2, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65])
    def row(i):
        return dict(rank=rng.choice([0, 1, -1, number(rng)]), name=rng.choice(STRINGS),
                    marks=[i, number(rng)])
    rows = [row(i) for i in range(size)]
    if index % 4 in (0, 1):
        rows.sort(key=lambda x: x["rank"], reverse=index % 4 == 1)
    elif index % 4 == 2:
        for item in rows:
            item["rank"] = 0
    low = rng.randrange(size + 1)
    high = rng.randrange(low, size + 1)
    pos = rng.choice([0, size - 1, 1, high - low, high - low - 1, number(rng)])
    if index % 3 == 0:
        low, high = rng.choice([(-1, size), (0, HIGH), (size, 0), (LOW, 0)])
    fill = rng.randrange(8) == 0
    value = row(size)
    request = dict(rows=rows, low=low, high=high, index=pos, value=value, fill=fill)
    selected = rows[low + pos] if 0 <= low <= high <= size and 0 <= pos < high - low else None
    updated = rows.copy()
    changed = fill or 0 <= pos < size
    if fill:
        updated = [value] * size
    elif changed:
        updated[pos] = value
    ranks = [item["rank"] for item in updated]
    reply = dict(selected=selected, changed=changed,
                 sorted=sorted(updated, key=lambda x: x["rank"]),
                 merged=sorted(rows + updated, key=lambda x: x["rank"]),
                 minimum=ranks.index(min(ranks)) if ranks else None,
                 maximum=ranks.index(max(ranks)) if ranks else None,
                 lower=sum(row["rank"] < value["rank"] for row in updated),
                 upper=sum(row["rank"] <= value["rank"] for row in updated), original=rows)
    return wire(request, index % 2 == 0), wire(reply), size


def duplicates(items):
    # Counter retains the order of the first occurrence, even for later ties.
    return [key for key, count in Counter(items).items() if count > 1]


def bounds(seed, index):
    rng = random.Random(f"bounds/{seed}/{index}")
    size = rng.choice([2, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65])
    category = index % 12
    if category == 0:
        items = []
    elif category == 1:
        items = [number(rng)]
    elif category == 2:
        # First appearances and second appearances have different orders.
        items = [HIGH, LOW, 0, LOW, HIGH, LOW, 0]
    elif category == 3:
        items = [number(rng)] * size
    elif category == 4:
        items = sorted(rng.sample(range(-1000, 1000), size), reverse=True)
    elif category < 8:
        items = [rng.randrange(-4, 5) for _ in range(size)]
    else:
        items = [number(rng) for _ in range(size)]

    # Cover every ordered pair of signed edges, then sample the full Int range.
    if index < len(NUMBERS):
        pivot, targets = NUMBERS[index], NUMBERS.copy()
    else:
        pivot = rng.randint(LOW, HIGH)
        targets = [LOW, HIGH, 0, pivot, number(rng), rng.randint(LOW, HIGH)]
    if items:
        targets.extend([min(items), rng.choice(items), max(items)])

    # Count on the unsorted input. Python's unbounded sum and floor division
    # give the exact signed midpoint, even when the sum cannot fit in Int.
    positions = [dict(lower=sum(item < target for item in items),
                      upper=sum(item <= target for item in items),
                      midpoint=(pivot + target) // 2) for target in targets]
    request = dict(items=items, pivot=pivot, targets=targets)
    reply = dict(unique=len(set(items)) == len(items), duplicates=duplicates(items),
                 positions=positions)
    return wire(request), wire(reply), 2 + 3 * len(targets)


def checked_fold(items, initial, operation):
    value = initial
    for item in items:
        value = operation(value, item)
        if not LOW <= value <= HIGH:
            return None
    return value


def integer_power(base, exponent):
    if exponent < 0 and abs(base) != 1:
        return "DivisionByZero" if base == 0 else "InexactDivision"
    if base in (-1, 1):
        return str(base if exponent % 2 else 1)
    # For |base| >= 2, even 2**64 is too large, including with a minus sign.
    # Bound the independent calculation before calling Python's arbitrary-precision pow.
    if base and exponent >= 64:
        return "Overflow"
    result = pow(base, exponent)
    return str(result) if LOW <= result <= HIGH else "Overflow"


def arithmetic(seed, index):
    rng = random.Random(f"arithmetic/{seed}/{index}")
    edges = [0, 1, -1, LOW, HIGH, LOW + 1, HIGH - 1, -2, 2]
    if index < len(edges) ** 2:
        a, b = edges[index // len(edges)], edges[index % len(edges)]
    else:
        a, b = number(rng), number(rng)
    value = rng.choice([a, b, number(rng), number(rng)])
    powers = [(0, 0), (0, LOW), (2, -1), (-1, LOW), (-1, HIGH), (-2, 63),
              (2, 63), (LOW, 1), (HIGH, 1), (0, HIGH), (2, 62), (2, HIGH)]
    if index < len(powers):
        base, exponent = powers[index]
    else:
        base = rng.choice([-2, -1, 0, 1, 2, number(rng)])
        exponent = rng.choice([number(rng), rng.randrange(-4, 68)])
    # Exactly representable integer squares isolate sqrt from parsing and rounding.
    root = rng.randrange(1 << 26)
    square = -(root * root + 1) if index % 3 == 0 else root * root
    request = dict(left=a, right=b, value=value, base=base, exponent=exponent, square=square)
    gcd = math.gcd(a, b)
    lcm = abs(a * b) // gcd if gcd else 0
    if b == 0:
        ceiling = nearest = "DivisionByZero"
    elif a == LOW and b == -1:
        ceiling = nearest = "Overflow"
    else:
        ratio = Fraction(a, b)
        ceiling, nearest = str(math.ceil(ratio)), str(round(ratio))
    result = dict(low=min(a, b), high=max(a, b), middle=(a + b) // 2,
                  bounded=min(b, max(a, value)) if a <= b else None,
                  magnitude=abs(value) if value != LOW else None,
                  sign=(value > 0) - (value < 0), even=value % 2 == 0, odd=value % 2 != 0,
                  gcd=gcd if gcd <= HIGH else None, lcm=lcm if lcm <= HIGH else None,
                  ceiling=ceiling, nearest=nearest,
                  power=integer_power(base, exponent), root=str(root) if square >= 0 else "NonFinite")
    return wire(request), wire(result), len(result)


def stdlib(seed, index):
    rng = random.Random(f"stdlib/{seed}/{index}")
    size = rng.choice([2, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65])
    category = index % 16
    if category == 0:
        items = []
    elif category == 1:
        items = [rng.choice(NUMBERS)]
    elif category == 2:
        # Overflow before cancellation, even though the final sum fits.
        edge = rng.choice([LOW, HIGH])
        delta = -1 if edge == LOW else 1
        items = [edge, delta, -delta]
    elif category == 3:
        # A later zero cannot erase an overflowing prefix.
        items = [rng.choice([LOW, HIGH]), rng.choice([2, 3, 4]), 0]
    elif category == 4:
        items = [number(rng)] * size
    elif category == 5:
        items = sorted(rng.sample(range(-1000, 1000), size), reverse=bool(rng.randrange(2)))
    elif category < 10:
        items = [rng.randrange(-4, 5) for _ in range(size)]
    else:
        items = [number(rng) for _ in range(size)]
    needle = rng.choice(items) if items and rng.randrange(2) else number(rng)
    updates = [rng.choice(items)] if items else []
    if index % 3:
        updates.append(needle)
    if index % 5 == 0:
        # Fresh keys force growth while the old columns are still observable.
        updates.extend(rng.sample(range(10000, 20000), 65))
        updates.append(updates[0])

    def summarize(values):
        found = needle in values
        return dict(ordered=values == sorted(values), found=found, count=values.count(needle),
                    index=values.index(needle) if found else None,
                    sum=checked_fold(values, 0, operator.add),
                    product=checked_fold(values, 1, operator.mul),
                    minimum=min(values, default=None), maximum=max(values, default=None))

    counts = Counter(items)

    def snapshot():
        values = list(counts.values())
        return dict(present=needle in counts, keys=list(counts), values=values,
                    summary=summarize(values))

    before = snapshot()
    for key in updates:
        counts[key] = len(counts)
    request = dict(items=items, needle=needle, updates=updates)
    reply = dict(input=summarize(items), before=before, after=snapshot())
    return wire(request), wire(reply), len(items) + len(updates)


# These UTF-8 keys all start at the last slot in tables with up to 64 slots
# under the current FNV-1a string hash. Linear probing wraps across zero.
CLUSTER = ["k61", "k83", "k115", "k159", "k160", "k285", "k362", "k414",
           "k458", "k599", "k627", "k692", "k753", "k807", "k951", "k1013"]


def mutations(seed, index):
    rng = random.Random(f"mutations/{seed}/{index}")
    edits, outcomes = [], []
    items, entries = [], {}

    def step(action, pos, key, erase=False, cancel=False, save=False):
        value = rng.choice(STRINGS)
        edits.append(dict(action=action, index=pos, key=key, value=value,
                          erase=erase, cancel=cancel, save=save))
        # Python accepts negative indices and clamps insertions. Panda checks
        # both bounds before either collection edit becomes visible.
        valid = action == "pop" or 0 <= pos < len(items) or (action == "insert" and pos == len(items))
        committed = valid and not cancel
        removed = previous = saved = None
        if committed:
            previous = entries.get(key)
            if erase:
                entries.pop(key, None)
            else:
                entries[key] = value
            if action == "insert":
                items.insert(pos, value)
            elif action == "remove":
                removed = items.pop(pos)
            elif items:
                removed = items.pop()
        if save or not committed:
            saved = dict(items=items.copy(), entries=entries.copy())
        outcomes.append(dict(committed=committed, removed=removed, previous=previous, saved=saved))

    dense = index % 4 == 0
    if dense:
        keys = rng.sample(CLUSTER, rng.randint(9, 16))
        step("pop", 0, keys[0], erase=True, save=True)
        step("insert", -1, keys[0])
        for key in keys:
            step("insert", len(items), key)
        victim = rng.choice(keys[:-1])
        step("remove", 0, victim, erase=True, cancel=True)
        step("remove", 0, victim, erase=True, save=True)
        step("insert", 0, victim, save=True)
    else:
        keys = rng.sample(STRINGS, rng.randint(1, 10))

    count = rng.randint(12, 30)
    for i in range(count):
        action = rng.choice(["insert", "insert", "remove", "pop"])
        size = len(items)
        pos = rng.choice([0, size - 1, size, rng.randrange(size + 1)])
        if rng.randrange(5) == 0:
            pos = rng.choice([-1, size + 1, LOW, HIGH])
        key = rng.choice(keys)
        step(action, pos, key, erase=bool(rng.randrange(2)),
             cancel=rng.randrange(7) == 0, save=i + 1 == count or rng.randrange(5) == 0)

    if dense:
        for key in rng.sample(list(entries), len(entries)):
            step("pop", 0, key, erase=True)
        while items:
            step("pop", 0, keys[0], erase=True)
        step("pop", 0, keys[0], erase=True, save=True)
        step("insert", 0, keys[0], save=True)
    return wire(edits, index % 2 == 0), wire(outcomes), len(edits)


# Unicode White_Space excludes U+001C..U+001F, unlike Python's str.isspace().
WHITE_SPACE = ("\t\n\v\f\r \u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004"
               "\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000")
TEXT_LIMIT = 16 * 1024 * 1024
TEXT_UNITS = list(WHITE_SPACE) + [
    "\x00", "\x1c", "\x1d", "\x1e", "\x1f", "\x7f", "\x80", "\u07ff", "\u0800",
    "\ud7ff", "\ue000", "\uffff", "\U00010000", "\U0010ffff", "\ufeff", "\u200b",
    "a", "A", "Zz", "ß", "İ", "K", "é", "e\u0301", "\u0301", "東京", "🐼", "\r\n",
    "$&", "\"\\",
]
TEXT_EDGES = [
    ("", "", HIGH), ("", "🐼", -1), (WHITE_SPACE, "\u0085", 0),
    ("\x1c\x1d\x1e\x1f", "\x1d", 1), ("\0\x7f", "\0", 2), ("\x80", "", LOW),
    ("\u0085\ufeff\u200b\u3000", "\ufeff", 3), ("🐼", "\ufeff", TEXT_LIMIT // 4 + 1),
    ("aaaaa", "aa", HIGH), ("🐼🐼🐼", "🐼🐼", 2), ("ée\u0301é", "é", 2),
    ("\n\r\nA\r\r\nB\rC\n\n", "\r\n", 1),
    ("🐼\0🐼\0end", "🐼\0", 1), ("start\0é\0é", "\0é", 2),
    ("e\u0301", "é", 3), ("e\u0301", "\u0301", 0), ("🐼\0", "🐼\0", 1),
    ("a\0b", "", 2), ("🐼", "🐼🐼", 1),
]


def text(seed, index):
    rng = random.Random(f"text/{seed}/{index}")
    if index < len(TEXT_EDGES):
        value, pattern, times = TEXT_EDGES[index]
    else:
        unit = rng.choice(TEXT_UNITS)
        value = "".join(rng.choices(TEXT_UNITS, k=rng.randrange(16)))
        if index % 4 == 0:
            value = unit * rng.randint(1, 9)
            pattern = unit * rng.randint(1, 4)
        elif index % 4 == 1:
            value = rng.choice(WHITE_SPACE) + value + rng.choice(WHITE_SPACE)
            pattern = rng.choice([unit, "", value])
        else:
            start = rng.randrange(len(value) + 1)
            pattern = value[start:start + rng.randint(1, 4)] if index % 4 == 2 else unit
        # Large counts only produce an empty result or a checked failure.
        oversized = TEXT_LIMIT // max(1, len(value.encode())) + 1
        times = rng.choice([LOW, -1, 0, 1, 2, 3, 5, oversized, HIGH])
    replacement = rng.choice(["", "$&", rng.choice(TEXT_UNITS)])
    request = dict(value=value, pattern=pattern, replacement=replacement, times=times)

    # Only LF and CRLF delimit lines. A final delimiter adds no extra line.
    lines = value.replace("\r\n", "\n").split("\n")
    if lines[-1] == "":
        lines.pop()
    raw = value.encode()
    forms = dict(blank=all(c in WHITE_SPACE for c in value), ascii=value.isascii(),
                 trimmed=value.strip(WHITE_SPACE), trim_start=value.lstrip(WHITE_SPACE),
                 trim_end=value.rstrip(WHITE_SPACE), lower=raw.lower().decode(),
                 upper=raw.upper().decode(), lines=lines)
    repeated = value * times if times >= 0 and len(raw) * times <= TEXT_LIMIT else None
    reply = dict(forms=forms, starts=value.startswith(pattern), ends=value.endswith(pattern),
                 without_prefix=value.removeprefix(pattern), without_suffix=value.removesuffix(pattern),
                 order=(value > pattern) - (value < pattern),
                 count=value.count(pattern) if pattern else None,
                 pieces=value.split(pattern) if pattern else None,
                 replaced=value.replace(pattern, replacement) if pattern else None,
                 replaced_first=value.replace(pattern, replacement, 1) if pattern else None,
                 replaced_last=replacement.join(value.rsplit(pattern, 1)) if pattern else None,
                 repeated=repeated)
    return wire(request, index % 2 == 0), wire(reply), len(forms) + len(reply) - 1


PATH_EDGES = [
    ("", "txt"), ("/\\", ""), ("a/.", "x"), ("..", ""), ("foo.txt/", "x"),
    ("folder\\file\\", "old"), ("C:\\🐼//e\u0301.旧", "新"), ("/dir.name/file", ""),
    (".env", "local"), (".env.local", ""), (".././a.tar.gz", "bz2"), ("dir/..name", "x"),
    ("a..", ""), ("a.", "x"), ("...", ""), ("..foo", ""), ("...foo", ""),
    ("d/..foo", ""), ("d\\...foo", ""), ("....", ""), ("a\0/b", "x"), ("a.b\0", ""),
    ("a.txt", "\0"), ("file", ".txt"), ("file", "tar.gz"), ("a", "b/c"), ("a", "b\\c"),
    ("a.b", "."), ("a.b", ".."), ("a.b", "../secret"), ("a.b", "C:x"), ("a.b", "🐼:x"),
    ("dir/.env.local", ".cfg"), ("dir/a.tar.gz", "b.v2"), ("a.", "file."), ("a..", "..."),
    ("C:", "log"), ("C:a/..", "d:name"), ("C:..\\..\\a", "新"), ("d:\\..", "x"),
    ("//host", "x"), ("//host/share/../..", "a"), (r"\\host\share\file", "b"),
    ("//host/../x", "x"), ("//?/C:/x", "y"), ("//./x", "y"), ("///host/share/..", "z"),
    ("//", "x"), ("./C:/foo", "a"), ("a/../C:", "x"), ("\\a/../../", "/"),
    ("1:/x", "1:foo"), ("猫:/x", "猫:/y"), ("/a\0/../b", "foo"),
]


def normalize_path(value):
    """Isolate the lexical root and delegate dot reduction to Python."""
    if "\0" in value or len(value.encode()) > TEXT_LIMIT:
        return None
    value = value.replace("\\", "/")
    if re.match(r"//[^/]", value):
        parts = re.split("/+", value[2:], maxsplit=2)
        if len(parts) < 2 or parts[0] in {".", "..", "?"} or parts[1] in {"", ".", ".."}:
            return None
        tail = posixpath.normpath("/" + (parts[2] if len(parts) == 3 else ""))
        return "//" + "/".join(parts[:2]) + tail.rstrip("/")
    drive = value[:2] if re.match("[a-zA-Z]:", value) else ""
    body = value[len(drive):]
    clean = posixpath.normpath(re.sub("^/+", "/", body))
    if drive:
        return drive + (clean if clean != "." else "")
    return "./" + clean if re.match("[a-zA-Z]:", clean) else clean


def paths(seed, index):
    rng = random.Random(f"paths/{seed}/{index}")
    if index < len(PATH_EDGES):
        value, replacement = PATH_EDGES[index]
    else:
        parts = STRINGS + [".", "..", "...", ".env", ".env.local", "a.", "a..b", "file.tar.gz", "Z:"]
        prefix = rng.choice(["", "", "", "/", "C:", "D:/", "./", "//", "///", "\\\\s\\a\\", "../"])
        value = prefix + "".join(rng.choice(parts) + rng.choice(["/", "\\", "/\\", "//"])
                                 for _ in range(rng.randrange(5))) + rng.choice(parts)
        invalid = rng.choice(["a/b", "a\\b", ".x", "\0"])
        replacement = rng.choice(["", "txt", "🐼", rng.choice(parts), invalid])

    # Split into components without interpreting drive prefixes or dot directories.
    trimmed = value.rstrip("/\\")
    name = re.split(r"[/\\]", trimmed)[-1]
    parent = trimmed[:-len(name) - 1] or (value[:1] if value.startswith(("/", "\\")) else "")
    absolute = bool(re.match(r"(?:[A-Za-z]:)?[/\\]", value))
    joined = None
    if (replacement and "\0" not in value + replacement
            and not re.match(r"[/\\]|[\x00-\x7f]:", replacement)):
        candidate = posixpath.join(value.replace("\\", "/"), replacement.replace("\\", "/"))
        if len(candidate.encode()) <= TEXT_LIMIT:
            joined = candidate
    fields = name.split(".")
    suffix = fields.pop() if "." in name[1:] and name != ".." else ""
    stem = ".".join(fields)

    def edit(new_name):
        candidate = value[:-len(name)] + new_name
        if new_name not in ("", ".", "..") and len(candidate.encode()) <= TEXT_LIMIT:
            return candidate

    with_name = with_stem = with_extension = None
    if (name not in ("", ".", "..") and not value.endswith(("/", "\\")) and "\0" not in value
            and not set(replacement).intersection("\0/\\")):
        if "." not in replacement:
            with_extension = edit(stem + ("." + replacement if replacement else ""))
        if (replacement not in ("", ".", "..")
                and not re.match(r"[\x00-\x7f]:", replacement)):
            with_name = edit(replacement)
            with_stem = edit(replacement + name[len(stem):])
    request = dict(value=value, replacement=replacement)
    reply = dict(name=name, parent=parent, absolute=absolute, normalized=normalize_path(value),
                 joined=joined, stem=stem, extension=suffix, with_name=with_name,
                 with_stem=with_stem, with_extension=with_extension)
    return wire(request, index % 2 == 0), wire(reply), len(reply)


def sets(seed, index):
    rng = random.Random(f"sets/{seed}/{index}")
    sizes = [1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65]
    pool = rng.sample(STRINGS, rng.randint(1, len(STRINGS)))
    left = rng.choices(pool, k=rng.choice(sizes))
    right = rng.choices(pool, k=rng.choice(sizes))
    category = index % 16
    if category == 0:
        left, right = [], []
    elif category == 1:
        left = []
    elif category == 2:
        right = []
    elif category == 3:
        left = ["é", "", "🦊", "é", "a\0b", ""]
        right = ["e\u0301", "🦊", "", "e\u0301"]
    elif category == 4:
        left = [pool[0]] * len(left)
        right = [pool[0]] * len(right)
    elif category == 5:
        right = left
    elif category == 6:
        right = left[:rng.randint(1, len(left))]
    elif category == 7:
        right = left[rng.randrange(len(left)):]
    elif category == 8:
        right = left[:-1] + ["missing"]
    elif category == 9:
        right = left + [rng.choice(pool)]
    elif category == 10:
        left = rng.sample(CLUSTER, len(CLUSTER))
        right = left[::-2] * 2
    elif category == 11:
        keys = [f"東京{i}" for i in rng.sample(range(1000), 65)]
        left, right = keys[:40] * 2, keys[25:][::-1]
    elif category == 12:
        # A normalizing comparison would report both a prefix and a suffix.
        left, right = ["é"], ["e\u0301"]
    elif category == 13:
        # A singleton result can share the original array's storage.
        left, right = [rng.choice(pool)], []
    elif category == 14:
        keys = rng.sample(CLUSTER, len(CLUSTER))
        left, right = keys[::2] * 2, keys[1::2] * 3

    joined = left + right
    needle = rng.choice(joined) if joined and rng.randrange(2) else rng.choice(STRINGS)

    def snapshot(items):
        last = max((i for i, item in enumerate(items) if item == needle), default=None)
        return dict(items=items, starts=items[:len(right)] == right,
                    ends=not right or items[-len(right):] == right, last=last,
                    unique=len(set(items)) == len(items), duplicates=duplicates(items))

    distinct = dict.fromkeys(left).keys()
    other = set(right)
    union = list(dict.fromkeys(joined))
    exclusive = distinct ^ other
    edited = left.copy()
    if edited:
        edited[0] = needle
    edited.extend(right)
    request = dict(left=left, right=right, needle=needle)
    reply = dict(before=snapshot(left), union=union,
                 intersection=[key for key in distinct if key in other],
                 difference=[key for key in distinct if key not in other],
                 symmetric_difference=[key for key in union if key in exclusive],
                 subset=distinct <= other, disjoint=distinct.isdisjoint(other),
                 after=snapshot(edited), counts=Counter(edited))
    return wire(request, index % 2 == 0), wire(reply), len(joined)


def reorder(seed, index):
    rng = random.Random(f"reorder/{seed}/{index}")
    size = rng.choice([0, 1, 2, 3, 7, 8, 9, 16, 17, 33])
    keys = rng.sample(CLUSTER if index % 4 == 0 else STRINGS, 12)

    def value():
        return None if rng.randrange(4) == 0 else [number(rng) for _ in range(rng.randrange(4))]

    initial = [value() for _ in range(size)]
    if size > 1:
        initial[0], initial[-1] = [number(rng)], None
    items, table = initial.copy(), {}
    edits, outcomes = [], []

    def step(first, second, key, default, incoming, *, probe=False, reverse=False, cancel=False):
        edits.append(dict(probe=probe, first=first, second=second, reverse=reverse,
                          key=key, value=default, incoming=incoming, cancel=cancel))
        selected = None
        if not reverse and not (0 <= first < size and 0 <= second < size):
            status = "bounds"
        elif cancel:
            status = "cancelled"
        else:
            status = "swapped" if probe else "committed"
            if not probe:
                # A stored None is a hit. Keep the result even if the merge replaces it.
                selected = table.setdefault(key, default)
                table.update(incoming)
            if reverse:
                items.reverse()
            else:
                items[first], items[second] = items[second], items[first]
        outcomes.append(dict(status=status, selected=selected, items=items.copy(),
                             keys=list(table), values=list(table.values())))

    step(0, 0, keys[0], None, {}, reverse=True)
    bad = rng.choice([LOW, -1, size, HIGH])
    for first, second in [(bad, 0), (0, bad), (bad, bad), (0, 0)]:
        step(first, second, keys[0], None, {}, probe=True)
    step(0, 0, keys[0], [1], {keys[1]: None, keys[0]: [], keys[2]: [2]}, reverse=True)
    step(0, size, keys[3], [], {keys[0]: None})
    step(0, 0, keys[3], [3], {keys[1]: []}, reverse=True, cancel=True)
    step(0, size - 1, keys[0], [4], {keys[0]: None})
    if index % 4 == 0:
        step(0, 0, keys[1], [], {k: value() for k in keys[::-1]}, reverse=True)

    for _ in range(rng.randint(5, 12)):
        positions = [0, size - 1, rng.randrange(size + 1), bad]
        incoming = {k: value() for k in rng.sample(keys, rng.randrange(6))}
        step(rng.choice(positions), rng.choice(positions), rng.choice(keys), value(), incoming,
             reverse=bool(rng.randrange(2)), cancel=rng.randrange(5) == 0)
    return wire(dict(items=initial, edits=edits), index % 2 == 0), wire(outcomes), len(edits)


def shrink(seed, index):
    rng = random.Random(f"shrink/{seed}/{index}")
    keys = rng.sample(CLUSTER, 10) if index % 8 == 0 else rng.sample(STRINGS, rng.randint(2, 4))
    items, table = [], {}
    edits, outcomes = [], []

    def step(key, keep, *, clear_map=False, append=False, value=None, cancel=False, probe=False):
        edits.append(dict(probe=probe, keep=keep, clear_map=clear_map, append=append,
                          key=key, value=value, cancel=cancel))
        was_missing = key not in table
        # A slice starting at None clears the list. Reject lengths Python would clamp.
        if keep is not None and not 0 <= keep <= len(items):
            status = "bounds"
        elif cancel:
            status = "cancelled"
        else:
            status = "committed"
            del items[keep:]
            if clear_map:
                table.clear()
            if append:
                items.append(value)
                table[key] = value
        outcomes.append(dict(status=status, items=items.copy(), entries=table.copy(),
                             was_missing=was_missing, present=key in table, selected=table.get(key, [])))

    first, second = keys[:2]
    step(first, None, clear_map=True)
    for key in keys:
        step(key, len(items), append=True, value=[number(rng)])
    step(first, len(items), append=True)  # Replace a present value with None.
    bad = [LOW, -1, len(items) + 1, 1 << 32, HIGH][index % 5]
    step(first, len(items), probe=True)
    step(second, bad, probe=True)
    step(second, bad, clear_map=True)
    step(first, None, clear_map=True, append=True, value=[], cancel=True)
    step(first, 1, clear_map=True, cancel=True)
    step(second, rng.randrange(1, len(items)))
    step(first, None, clear_map=True)
    step(second, 0, append=True, value=[])
    step(first, 1, append=True, value=[number(rng)])
    step(first, 0, clear_map=True)

    for _ in range(rng.randint(5, 12)):
        size = len(items)
        keep = rng.choice([None, 0, size, size - 1, size + 1, rng.randrange(size + 1), bad])
        value = None if rng.randrange(4) == 0 else [number(rng) for _ in range(rng.randrange(4))]
        step(rng.choice(keys), keep, clear_map=rng.randrange(3) == 0,
             append=rng.randrange(3) != 0, value=value, cancel=rng.randrange(5) == 0)
    return wire(edits, index % 2 == 0), wire(outcomes), len(edits)


def rotate(seed, index):
    rng = random.Random(f"rotate/{seed}/{index}")
    sizes = [0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33]
    size = sizes[index] if index < len(sizes) else rng.choice(sizes)
    initial = rng.choices(STRINGS, k=size)
    items, table = initial, {}
    edits, outcomes = [], []

    def step(distance, low, high, key, pos, *, erase=False, cancel=False, probe=False):
        nonlocal items
        edits.append(dict(probe=probe, distance=distance, low=low, high=high,
                          key=key, erase=erase, cancel=cancel, index=pos))
        part = None
        if not cancel and not probe:
            offset = distance % size if size else 0
            items = items[offset:] + items[:offset]
            # Reject negative or clamped ranges. A valid empty slice is [].
            if 0 <= low <= high <= size:
                part = items[low:high]
            if erase:
                table.pop(key, None)
            else:
                table[key] = part
        present = 0 <= pos < len(table)
        selected, value = list(table.items())[pos] if present else (None, None)
        outcomes.append(dict(items=items, part=part, key=selected, present=present, value=value))

    dense = index % 4 == 0
    keys = rng.sample(CLUSTER if dense else STRINGS, 12)
    a, b, c = keys[:3]
    step(size if size > 1 else HIGH, 0, size, a, 0, probe=True)
    step(1, 0, size, a, 0)
    step(-1, size, size, b, 1)
    step(LOW, LOW, size, a, 0)
    step(HIGH, 0, HIGH, c, 2)
    step(-2 * size if size > 1 else LOW, 0, size, b, -1, probe=True)
    step(0, 0, size, a, 1 << 32, probe=True)
    step(1, 0, size, b, 1, erase=True, cancel=True)
    step(-1, 0, size, b, 1, erase=True)
    step(size + 1, 0, size, b, 2)
    if dense:
        for pos, key in enumerate(keys[3:], 3):
            step(pos, 0, min(size, pos), key, pos)

    for _ in range(rng.randint(6, 14)):
        distance = rng.choice([0, -size, size, number(rng), rng.randint(LOW, HIGH)])
        low = rng.randrange(size + 1)
        high = rng.randrange(low, size + 1)
        if rng.randrange(3) == 0:
            low, high = rng.choice([(-1, size), (size, 0), (0, size + 1), (0, 1 << 32), (HIGH, LOW)])
        count = len(table)
        pos = rng.choice([0, count - 1, count, rng.randrange(count + 1), LOW, HIGH])
        step(distance, low, high, rng.choice(keys), pos,
             erase=rng.randrange(4) == 0, cancel=rng.randrange(5) == 0)
    return wire(dict(items=initial, edits=edits), index % 2 == 0), wire(outcomes), len(edits)


def parsing(seed, index):
    # Print Python's independently rounded binary64 value in fixed notation.
    # Decimal constructs from a string without applying the context precision.
    def fixed(number):
        text = format(number, "f")
        return text.rstrip("0").rstrip(".") if "." in text else text

    edges = [
        "0", "-0", "+0.000", "001.2", "1e-34", "10e-35", "1e-35", "1e34",
        "-0.00e2147483648", "1e2147483648", "-1e-2147483649", "9" * 34, "9" * 35,
        "9007199254740993", "-9007199254740995", "1.7976931348623157e308",
        "1.7976931348623159e308", "2.4703282292062327e-324", "2.4703282292062328e-324",
        "1.00000000000000011102230246251565404236316680908203125" + "0" * 1024 + "1",
        "1" + "0" * 2048 + "e-2048", "0." + "0" * 4095 + "1e4096",
        "", "+", ".1", "1.", "1_0", "0e+", "1e.1", "NaN", "Inf", "-inf", "４", "1\n",
    ]
    if index < len(edges):
        token = edges[index]
    else:
        rng = random.Random(f"parsing/{seed}/{index}")
        def digits():
            return "".join(rng.choices("0123456789", k=rng.choice([1, 2, 8, 17, 33, 34, 35, 64])))
        token = rng.choice(["", "-", "+", "-000", "000"]) + digits()
        if rng.randrange(2):
            token += "." + digits()
        if rng.randrange(2):
            exponent = rng.choice([-324, -35, -34, 0, 33, 34, 308, rng.randint(-400, 400)])
            token += rng.choice(["e", "E"]) + f"{exponent:+}"
        if rng.randrange(4) == 0:
            pos = rng.randint(0, len(token))
            token = token[:pos] + rng.choice([" ", "_", "e", "-", "\0", "１", "d"]) + token[pos:]
    exact, binary = None, None
    if re.fullmatch(r"[+-]?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?", token):
        f = float(token)
        try:
            d = Decimal(token)
        except InvalidOperation:
            # An inserted 'e' can turn a long digit suffix into an exponent
            # outside Python's decimal range. Only exact zero can still fit.
            d = Decimal(0) if Decimal(re.split("[eE]", token)[0]).is_zero() else None
        if d is not None and d.is_zero():
            exact = "0"
        elif d is not None and -34 <= d.adjusted() <= 33:
            text = fixed(d)
            if len(text.partition(".")[2]) <= 34 and len(text.replace(".", "").lstrip("-0")) <= 34:
                exact = text
        if math.isfinite(f):
            binary = fixed(Decimal(repr(f)))
    digits = token.isascii() and token.isdigit()
    return wire(token), wire(dict(exact=exact, binary=binary, digits=digits)), 3


def calendar_rows(seed, index):
    day = 86_400_000
    boundaries = [
        (0, 0), (-1, 1), (-day, -1), (day - 1, -1), (day, 0),
        (LOW, -1), (LOW, 1), (HIGH, 1), (HIGH, -1), (LOW + day, -1), (HIGH - day, 1),
        (-62_167_219_200_000, -1), (253_402_300_799_999, 1), (0, HIGH), (0, LOW),
    ]
    if index < len(boundaries):
        ms, shift = boundaries[index]
    else:
        rng = random.Random(f"calendar/{seed}/{index}")
        ms = rng.randint(LOW, HIGH)
        # Probe the first and last whole-day shifts that stay in the signed range.
        edge = rng.choice([-((ms - LOW) // day), (HIGH - ms) // day])
        shift = rng.choice([edge + rng.randint(-1, 1), rng.randint(-100_000, 100_000),
                            rng.randint(LOW, HIGH), 0, -1, 1])
    days, offset = divmod(ms, day)
    # Shift by whole 400-year periods to keep datetime in its supported range.
    eras, rest = divmod(days, 146_097)
    stamp = date(1970, 1, 1) + timedelta(days=rest)
    last = monthrange(stamp.year, stamp.month)[1]
    parts = [stamp.year + 400 * eras, stamp.month, stamp.day, last, stamp.isoweekday(), ms]
    target = ms + shift * day
    result = dict(date=parts, split=[days, offset, ms], shifted=target if LOW <= target <= HIGH else None)
    return wire(dict(instant=ms, shift=shift)), wire(result), 10


def byte_views(seed, index):
    rng = random.Random(f"byte_views/{seed}/{index}")
    sizes = [0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64, 65]
    size = sizes[index] if index < len(sizes) else rng.choice(sizes)
    initial = rng.randrange(256)
    data = bytearray([initial]) * size
    edits, outcomes = [], []

    def step(pos, value, low=0, high=size, start=0, end=size, probe=0):
        edits.append(dict(index=pos, value=value, low=low, high=high,
                          start=start, end=end, probe=probe))
        # Distinguish a rejected slice from a valid slice with an absent byte.
        window = None
        if 0 <= low <= high <= size and 0 <= start <= end <= high - low:
            view = memoryview(data)[low:high][start:end]
            selected = view[probe] if 0 <= probe < len(view) else None
            window = dict(length=len(view), selected=selected)
        before = data[pos] if 0 <= pos < size else None
        changed = before is not None and 0 <= value <= 255
        if changed:
            data[pos] = value
        outcomes.append(dict(window=window, before=before, changed=changed, bytes=list(data)))

    # Full-width bounds, including numbers that would become valid after truncation.
    step(0, 0)
    step(size - 1, 255, size, size, 0, 0)
    step(0, 256, 0, size, 0, size + 1)
    step(0, 1 << 32, -1, size)
    step(1 << 32, 1, 0, size, 0, 1 << 32)
    step(-1, 1, 0, size, 0, size, HIGH)
    if size >= 3:
        step(2, 128)
        step(1, -1, 1, size, 1, 2)
    for _ in range(rng.randint(6, 15)):
        low = rng.randrange(size + 1)
        high = rng.randint(low, size)
        start = rng.randrange(high - low + 1)
        end = rng.randint(start, high - low)
        bad = rng.choice([-1, LOW, HIGH, 1 << 32])
        pos = rng.choice([0, size - 1, size, rng.randrange(size + 1), bad])
        value = rng.choice([rng.randrange(256), 0, 255, 256, bad])
        probe = rng.choice([0, end - start - 1, end - start, bad])
        if rng.randrange(4) == 0:
            start, end = rng.choice([(bad, end), (1, 0), (0, high - low + 1)])
        step(pos, value, low, high, start, end, probe)
    return wire(dict(size=size, initial=initial, edits=edits)), wire(outcomes), len(edits)


def buckets(seed, index):
    rng = random.Random(f"buckets/{seed}/{index}")
    keys = rng.sample(CLUSTER, 10) if index % 4 == 0 else rng.sample(STRINGS, 3)
    table, edits, outcomes = {}, [], []

    def step(key, action, pos=0, cancel=False):
        value = [number(rng) for _ in range(rng.randrange(5))]
        edits.append(dict(key=key, action=action, index=pos, value=value, cancel=cancel))
        rows = table.get(key, [])
        valid = 0 <= pos < len(rows)
        previous = None
        if action in ("replace", "thaw", "extend") and not valid:
            status = "bounds"
        elif cancel:
            status = "cancelled"
        else:
            status = "committed"
            # Create fresh lists to preserve the old rows in every snapshot.
            if action == "append":
                rows = rows + [value]
            elif action == "fill":
                previous = rows[0] if rows else None
                rows = [value] * len(rows)
            elif action == "reverse":
                previous = rows[pos] if valid else None
                rows = rows[::-1]
            else:
                previous = rows[pos]
                new = previous + value if action == "extend" else value
                rows = rows[:pos] + [new] + rows[pos + 1:]
            table.pop(key, None)
            table[key] = rows
        outcomes.append(dict(status=status, previous=previous,
                             keys=list(table), rows=table.get(key)))

    hot = keys[0]
    step(hot, "thaw")  # An absent key must remain absent.
    for key in keys:
        step(key, "append")
    for _ in range(4):
        step(hot, "append")
    step(hot, "fill")
    step(hot, "extend", 1)
    step(keys[1], "replace", cancel=True)
    step(keys[1], "replace")
    step(hot, "thaw", 3)
    step(hot, "reverse", 2)
    step(keys[1], "extend", 1, cancel=True)  # Bounds precedes cancellation.

    for _ in range(rng.randint(5, 16)):
        key = rng.choice([hot, rng.choice(keys)])
        action = rng.choice(["append", "fill", "replace", "extend", "thaw", "reverse"])
        size = len(table[key])
        pos = rng.choice([0, size - 1, size, rng.randrange(size), -1, LOW, HIGH, 1 << 32])
        step(key, action, pos, cancel=rng.randrange(4) == 0)
    return wire(edits, index % 2 == 0), wire(dict(outcomes=outcomes, final=table)), len(edits)


def transfer(seed, index):
    rng = random.Random(f"transfer/{seed}/{index}")
    edits, states, stack, rows = [], [], [], []
    # Cross the 4/8 capacity boundaries, then reuse vacated and cleared slots.
    actions = ["pop"] + ["push"] * 9 + ["pop", "append", "cancel", "trim"]
    actions.extend(rng.choices(["push", "pop", "trim", "clear", "append", "cancel"],
                               weights=[6, 5, 2, 1, 2, 2], k=rng.randint(0, 16)))
    for action in actions:
        value, removed = number(rng), None
        if action == "push":
            stack.append([value, value])
        elif action == "pop" and stack:
            removed = stack.pop()
        elif action == "trim":
            value = rng.choice([0, len(stack), len(stack) + 1, LOW, HIGH, rng.randrange(len(stack) + 1)])
            if 0 <= value <= len(stack):
                del stack[value:]
        elif action == "clear":
            stack.clear()
        elif action == "append":
            rows.extend([[value], [value, 0]])
        edits.append(dict(action=action, value=value))
        states.append(dict(count=len(stack), removed=removed, saved=rows.copy()))
    return wire(edits), wire(states), len(edits)


PROGRAMS = {"ledger": ledger, "wire": codec, "quotes": quotes, "ordering": ordering, "stdlib": stdlib,
            "mutations": mutations, "text": text, "paths": paths, "sets": sets, "reorder": reorder,
            "shrink": shrink, "bounds": bounds, "rotate": rotate, "arithmetic": arithmetic,
            "transfer": transfer, "calendar": calendar_rows, "parsing": parsing,
            "buckets": buckets, "byte_views": byte_views}


def execute(cmd, data=b"", profile=False, no_write=None):
    out = subprocess.run(cmd, input=data, capture_output=True, timeout=120)
    if out.returncode or (out.stderr and not profile):
        raise RuntimeError(f"{cmd}: exit {out.returncode} {out.stderr[:1200]!r}")
    if profile:
        report = json.loads(out.stderr)
        counters = report["memory"]
        if counters["liveBytes"] or counters["liveBlocks"]:
            raise RuntimeError(f"managed storage remains live: {counters}")
        if counters["heapBytes"] < counters["peakLiveBytes"] + 16 * counters["allocations"]:
            raise RuntimeError(f"heap footprint cannot contain live data: {counters}")
        for name in ("allocations", "poolHits", "copiedBytes", "inPlaceWrites", "heapBytes"):
            if counters[name] != sum(site[name] for site in report["sites"]):
                raise RuntimeError(f"memory profile does not balance: {name}")
        if no_write is not None:
            site = next((s for s in report["sites"] if s["location"]["startByte"] == no_write), None)
            if site is None:
                raise RuntimeError(f"missing memory profile for no-op edit at byte {no_write}")
            writes = ("allocations", "poolHits", "copiedBytes", "inPlaceWrites")
            if not site["executions"] or any(site[name] for name in writes):
                raise RuntimeError(f"expected an edit without detaching or writing: {site}")
    return out.stdout


def test(args, directory, app, generate):
    source = ROOT / "benchmarks/fuzz" / (app + ".panda")
    native = directory / (app + EXE)
    wasm = directory / (app + ".wasm")
    panda = args.panda.resolve()
    execute([panda, "lint", source])
    execute([panda, "build", source, "-o", wasm])
    execute([panda, "build", source, "--target", "native", "-o", native])
    runs = [
        ([panda, "run", "--profile", "memory", source], True),
        ([panda, "run", "--profile", "memory", "--no-last-use", source], True),
        (["node", ROOT / "tools/run-wasm.mjs", wasm], False),
        ([native], False),
    ]
    # Direct probes only receive invalid positions or edits that change nothing.
    probe = {"reorder": b"items.swap!", "shrink": b"items.truncate!",
             "rotate": b"items.rotate!"}.get(app)
    no_write = source.read_bytes().index(probe) if probe else None
    total, invalid = 0, 0
    checksum = sha256()
    stop = args.start + args.cases
    for start in range(args.start, stop, 128):
        cases = [generate(args.seed, i) for i in range(start, min(start + 128, stop))]
        data = "".join(row + ("\n" if i % 2 else "\r\n")
                       for i, (row, _, _) in enumerate(cases, start)).encode()
        expected = "".join(row + "\n" for _, row, _ in cases).encode()
        checksum.update(expected)
        total += sum(count for _, _, count in cases)
        invalid += sum(row.startswith("$") for _, row, _ in cases)
        replay = f"--program {app} --seed {args.seed}"
        batch = f"{replay} --start {start} --cases {len(cases)}"
        for cmd, profile in runs:
            try:
                actual = execute(cmd, data, profile, no_write)
            except Exception as error:
                raise RuntimeError(f"batch {batch}: {error}") from error
            if actual != expected:
                lines = actual.split(b"\n")
                for i, (row, wanted, _) in enumerate(cases):
                    if i >= len(lines) or lines[i] != wanted.encode():
                        got = lines[i] if i < len(lines) else b"missing"
                        raise AssertionError(
                            f"{cmd}: {replay} --start {start+i} --cases 1\n"
                            f"input {row!r}\nexpected {wanted!r}\nfound {got!r}")
                raise AssertionError(f"{cmd} unexpected output length in batch {batch}")
    return {"cases": args.cases, "operations": total, "expectedDecodeErrors": invalid,
            "executionsPerCase": len(runs), "stdoutSha256": checksum.hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    parser.add_argument("--program", choices=PROGRAMS, help="run just one program")
    parser.add_argument("--seed", type=int, default=1729)
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--cases", type=int, default=512)
    args = parser.parse_args()
    if args.start < 0 or args.cases < 1:
        parser.error("start must be non-negative and cases must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        results = {name: test(args, Path(tmp), name, gen)
                   for name, gen in PROGRAMS.items() if args.program in (None, name)}
    print(json.dumps({"seed": args.seed, "start": args.start, "results": results}, indent=2))


if __name__ == "__main__":
    main()
