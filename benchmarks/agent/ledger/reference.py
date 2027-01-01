"""Independent exact-integer implementation of all four ledger operations."""
import json
import re
import sys

MAX = 2**63 - 1
balances = {}
receipts = {}


def word(name):
    # Match Unicode White_Space. Python also classifies four separators as spaces.
    return bool(name) and not any(c.isspace() and not "\x1c" <= c <= "\x1f" for c in name)


def apply(command):
    fields = command.split(" ")
    op = fields[0]
    if op not in ("credit", "debit", "move") or len(fields) != (4 if op == "move" else 3):
        return "invalid"
    source, target = fields[1], fields[-2]
    if not word(source) or not word(target) or op == "move" and source == target:
        return "invalid"
    if not re.fullmatch(r"\+?[0-9]+", fields[-1]):
        return "invalid"
    digits = fields[-1].lstrip("+0")
    if not digits or len(digits) > 19 or int(digits) > MAX:
        return "invalid"
    amount = int(digits)
    if op != "credit" and balances.get(source, 0) < amount:
        return "insufficient"
    if op != "debit" and balances.get(target, 0) + amount > MAX:
        return "overflow"
    if op != "credit":
        balances[source] -= amount
    if op != "debit":
        balances[target] = balances.get(target, 0) + amount
    return "ok"


def execute(line):
    if not line.startswith("once "):
        return apply(line)
    key, _, command = line[5:].partition(" ")
    if not word(key):
        return "invalid"
    if key in receipts:
        return "duplicate" if receipts[key] == command else "conflict"
    status = apply(command)
    if status == "ok":
        receipts[key] = command
    return status


sys.stdout.reconfigure(encoding="utf8", newline="\n")
for line in sys.stdin.buffer.read().decode().replace("\r\n", "\n").split("\n"):
    if line:
        print(execute(line))
print(json.dumps(balances, separators=(",", ":"), ensure_ascii=False))
