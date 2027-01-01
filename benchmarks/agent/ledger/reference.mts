import { readFileSync } from "node:fs";

const max = (1n << 63n) - 1n;
const balances = new Map<string, bigint>();
const receipts = new Map<string, string>();

function word(name: string): boolean {
  return name.length > 0 && !/\p{White_Space}/u.test(name);
}

function apply(command: string): string {
  const fields = command.split(" ");
  const [op, from, to] = fields;
  if (op === "move") {
    if (fields.length !== 4 || from === to || !word(to)) return "invalid";
  } else if ((op !== "credit" && op !== "debit") || fields.length !== 3) {
    return "invalid";
  }
  const raw = fields[fields.length - 1];
  if (!word(from) || !/^\+?[0-9]+$/.test(raw)) return "invalid";
  const amount = BigInt(raw);
  if (amount <= 0n || amount > max) return "invalid";

  const prior = balances.get(from) ?? 0n;
  const after = op === "credit" ? prior + amount : prior - amount;
  if (after < 0n) return "insufficient";
  if (after > max) return "overflow";
  if (op === "move") {
    const incoming = (balances.get(to) ?? 0n) + amount;
    if (incoming > max) return "overflow";
    balances.set(to, incoming);
  }
  balances.set(from, after);
  return "ok";
}

function execute(line: string): string {
  if (!line.startsWith("once ")) return apply(line);
  const key = line.split(" ", 2)[1];
  if (!word(key)) return "invalid";
  const previous = receipts.get(key);
  if (previous !== undefined) return previous === line ? "duplicate" : "conflict";
  const result = apply(line.slice(6 + key.length));
  if (result === "ok") receipts.set(key, line);
  return result;
}

for (const line of readFileSync(0, "utf8").split(/\r?\n/)) {
  if (line) console.log(execute(line));
}
// Keep numeric-looking keys in insertion order and preserve all 64 bits.
const rows = Array.from(balances, ([key, amount]) => JSON.stringify(key) + ":" + amount);
console.log("{" + rows.join(",") + "}");
