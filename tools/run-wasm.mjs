// Independent host. Run with node tools/run-wasm.mjs path/to/program.wasm
import { readFile } from "node:fs/promises";

if (process.argv.length !== 3) {
  console.error("Usage: node tools/run-wasm.mjs <file.wasm>");
  process.exit(2);
}

const bytes = await readFile(process.argv[2]);
if (!WebAssembly.validate(bytes)) throw new Error("Invalid WebAssembly module");

const module = await WebAssembly.compile(bytes);
const instance = await WebAssembly.instantiate(module, {
  panda: {
    print(value) {
      if (typeof value !== "bigint") throw new Error("Expected an i64 argument");
      process.stdout.write(value.toString() + "\n");
    },
  },
});

instance.exports._start();
