"""Check typed JSON, collection edits, rollback, sorting and standard library calls against Python."""
import argparse
from collections import Counter
from hashlib import sha256
import json
import operator
import os
from pathlib import Path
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
    reply = dict(selected=selected, changed=changed,
                 sorted=sorted(updated, key=lambda x: x["rank"]), original=rows)
    return wire(request, index % 2 == 0), wire(reply), size


def checked_fold(items, initial, operation):
    value = initial
    for item in items:
        value = operation(value, item)
        if not LOW <= value <= HIGH:
            return None
    return value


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


PROGRAMS = {"ledger": ledger, "wire": codec, "ordering": ordering, "stdlib": stdlib,
            "mutations": mutations}


def execute(cmd, data=b"", profile=False):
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
    return out.stdout


def test(args, directory, app, generate):
    source = ROOT / "benchmarks/fuzz" / (app + ".pnd")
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
                actual = execute(cmd, data, profile)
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
