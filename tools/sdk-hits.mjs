// Use the ordinary host and record only the counters in a test-only module.
import { writeFileSync } from "node:fs";
import { instance } from "./run-wasm.mjs";

const hits = [];
for (const [name, global] of Object.entries(instance.exports)) {
  if (name.startsWith("sdk.") && global.value) hits.push(Number(name.slice(4)));
}
writeFileSync(process.env.PANDA_SDK_HITS, JSON.stringify(hits));
