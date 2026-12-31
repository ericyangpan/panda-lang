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

function encodeBatch(values: Event[] | number[], iterations: number): void {
  let total = 0;
  for (let i = 1; i < iterations; ++i) total += Buffer.byteLength(JSON.stringify(values));
  if (iterations > 1) console.log(total);
  console.log(JSON.stringify(values));
}

const s = readFileSync(0, "utf8");
const iterations = Number(process.argv[3] ?? "1");
if (process.argv[2] === "decode") {
  let sum = 0;
  for (let i = 0; i < iterations; ++i) {
    const events: Event[] = JSON.parse(s);
    for (const item of events) {
      sum += Buffer.byteLength(item.city) + item.count;
      if (item.live) sum++;
    }
  }
  console.log(sum);
} else if (process.argv[2] === "encode") {
  const cities = ["Zürich", "北京", 'A "quoted" city', "São Paulo", "Bogotá", "Lima\nNorte"];
  const events = new Array<Event>(Number(s));
  for (let i = 0; i < events.length; ++i)
    events[i] = { city: cities[i % cities.length], count: i - 1, live: i % 3 === 0 };
  encodeBatch(events, iterations);
} else if (process.argv[2] === "integers" || process.argv[2] === "encode-events") {
  encodeBatch(JSON.parse(s), iterations);
} else if (s === "") {
  console.log(0);
} else if (s.startsWith("{")) {
  const groups: Record<string, Event[]> = JSON.parse(s);
  console.log(JSON.stringify(groups));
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
