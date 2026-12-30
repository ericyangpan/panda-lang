import { readFileSync } from "node:fs";

type Reading = { site: number; units: number };
type Event = { city: string; count: number; live: boolean };

function advance(steps: number): number {
  let state = 7;
  while (steps-- > 0) state = (state * 48271) % 2147483647;
  return state;
}

function summarize(size: number): number {
  const rows: Reading[] = [];
  for (let i = 0; i < size; ++i)
    rows.push({ site: i % 257, units: (i * 37) % 1009 });
  const snapshot = rows.slice();
  rows[0] = { site: 0, units: 91 };
  const totals = new Map<number, number>();
  for (const { site, units } of snapshot) totals.set(site, (totals.get(site) ?? 0) + units);
  let result = rows[0].units;
  for (const key of totals.keys()) result += totals.get(key)! * (key + 1);
  return result;
}

const s = readFileSync(0, "utf8");
if (s === "") {
  console.log(0);
} else if (s.startsWith("[{")) {
  const events: Event[] = JSON.parse(s);
  console.log(JSON.stringify(events));
} else if (s.startsWith("[")) {
  const numbers: number[] = JSON.parse(s);
  numbers.sort((a, b) => a - b);
  console.log(numbers.reduce((acc, x, i) => acc + x * (i + 1), 0));
} else if (s.startsWith("words")) {
  const tokens = s.trim().split(/\s+/u);
  console.log(tokens.reduce((acc, w, i) => acc + (i + 1) * Buffer.byteLength(w), 0));
} else {
  const n = Number(s);
  console.log(n < 0 ? advance(-n) : summarize(n));
}
