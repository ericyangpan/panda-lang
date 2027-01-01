"""Private grading oracle. Evaluate one complete input without running a submission."""
from copy import deepcopy
import csv
import io
import json
import re


MAX = 2**63 - 1
POSTINGS = ("credit", "debit", "move")


def number(raw):
    if re.fullmatch(r"\+?[0-9]+", raw):
        digits = raw.lstrip("+0") or "0"
        if len(digits) <= 19 and int(digits) <= MAX:
            return int(digits)
    return None


def word(value):
    return value and not any(c.isspace() and not "\x1c" <= c <= "\x1f" for c in value)


class Ledger:
    def __init__(self):
        self.balances = {}
        self.receipts = {}
        self.reversed = set()
        self.limits = {}
        self.frozen = set()

    def posting(self, line, inverse=False):
        fields = line.split(" ")
        op = fields[0]
        if op not in POSTINGS or len(fields) != (4 if op == "move" else 3):
            return "invalid"
        amount = number(fields[-1])
        if not amount or not all(map(word, fields[1:-1])):
            return "invalid"
        sender = None if op == "credit" else fields[1]
        receiver = None if op == "debit" else fields[-2]
        if sender == receiver:
            return "invalid"
        if inverse:
            sender, receiver = receiver, sender
        if sender:
            if self.balances.get(sender, 0) < amount:
                return "insufficient"
            if sender in self.frozen:
                return "frozen"
            self.balances[sender] -= amount
        if receiver:
            updated = self.balances.get(receiver, 0) + amount
            if updated > MAX:
                return "overflow"
            if updated > self.limits.get(receiver, MAX):
                return "limit"
            self.balances[receiver] = updated
        return "ok"

    def single(self, line):
        fields = line.split(" ")
        op = fields[0]
        if op == "once":
            return self.once(line, allow_batch=False)
        if op in ("freeze", "thaw") and len(fields) == 2 and word(fields[1]):
            (self.frozen.add if op == "freeze" else self.frozen.discard)(fields[1])
            return "ok"
        if op == "limit" and len(fields) == 3 and word(fields[1]):
            value = number(fields[2])
            if value is None:
                return "invalid"
            if value < self.balances.get(fields[1], 0):
                return "limit"
            self.limits[fields[1]] = value
            return "ok"
        return self.posting(line)

    def group(self, line, wrapped=False):
        op, _, rest = line.partition(" ")
        parts = rest.split(" | ")
        if len(parts) < 2:
            return "invalid"
        for part in parts:
            status = self.posting(part) if wrapped else self.single(part)
            if status != "ok" and not (op == "retry" and status == "duplicate"):
                return status
        return "ok"

    def once(self, line, allow_batch):
        key, _, body = line[5:].partition(" ")
        if not word(key):
            return "invalid"
        if key in self.receipts:
            return "duplicate" if self.receipts[key] == body else "conflict"
        if allow_batch and body.startswith("batch "):
            status = self.group(body, wrapped=True)
        else:
            status = self.posting(body)
        if status == "ok":
            self.receipts[key] = body
        return status

    def undo(self, keys):
        if not keys or not all(map(word, keys)):
            return "invalid"
        for key in keys:
            if key not in self.receipts:
                return "missing"
            if key in self.reversed:
                return "reversed"
            body = self.receipts[key]
            parts = body[6:].split(" | ") if body.startswith("batch ") else [body]
            for part in reversed(parts):
                status = self.posting(part, inverse=True)
                if status != "ok":
                    return status
            self.reversed.add(key)
        return "ok"

    def execute(self, line):
        op = line.partition(" ")[0]
        if op == "undo":
            return self.undo(line.split(" ")[1:])
        if op == "once":
            return self.once(line, allow_batch=True)
        if op in ("batch", "retry"):
            return self.group(line)
        return self.single(line)

    def report(self, options):
        if options is None:
            return json.dumps(self.balances, ensure_ascii=False, separators=(",", ":")) + "\n"
        ranked, active, top = options
        rows = [(k, n) for k, n in self.balances.items() if n or not active]
        if ranked:
            rows.sort(key=lambda row: -row[1])
        if top and top < len(rows):
            cutoff = rows[top - 1][1]
            rows = [row for row in rows if row[1] >= cutoff]
        stream = io.StringIO()
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(("account", "balance"))
        writer.writerows(rows)
        return stream.getvalue()


def expected(data):
    lines = [line for line in data.replace("\r\n", "\n").split("\n") if line]
    options = None
    if lines:
        header = re.fullmatch(r"report csv( ranked)?( active)?(?: top (\+?[0-9]+))?", lines[0])
        if header:
            ranked, active, count = header.groups()
            top = number(count) if count else None
            if not count or ranked and top:
                options = ranked, active, top
                lines.pop(0)
    ledger = Ledger()
    statuses = []
    for line in lines:
        # Every line runs on a copy. Only a successful non-preview line commits.
        tentative = deepcopy(ledger)
        preview = line.startswith("preview ")
        status = tentative.execute(line[8:] if preview else line)
        if status == "ok" and not preview:
            ledger = tentative
        statuses.append(status + "\n")
    return "".join(statuses) + ledger.report(options)
