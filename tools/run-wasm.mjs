// Independent host. Run with node tools/run-wasm.mjs path/to/program.wasm
import { readFile } from "node:fs/promises";
import { readSync } from "node:fs";
import { isUtf8 } from "node:buffer";
import { decimalText, math } from "./decimal.mjs";

const inputLimit = 16 * 1024 * 1024;
let pending;

function readStdin() {
  const chunks = [];
  let length = 0;
  let chunk = Buffer.allocUnsafe(65536);
  let filled = 0;
  while (length <= inputLimit) {
    let n;
    try {
      const available = Math.min(chunk.length - filled, inputLimit + 1 - length);
      n = readSync(0, chunk, filled, available, null);
    } catch (error) {
      if (error.code === "EINTR") continue;
      return null;
    }
    if (n === 0) {
      chunks.push(chunk.subarray(0, filled));
      const input = Buffer.concat(chunks, length);
      return isUtf8(input) ? input : null;
    }
    filled += n;
    length += n;
    if (filled === chunk.length) {
      chunks.push(chunk);
      chunk = Buffer.allocUnsafe(65536);
      filled = 0;
    }
  }
  return null;
}

if (process.argv.length !== 3) {
  console.error("Usage: node tools/run-wasm.mjs <file.wasm>");
  process.exit(2);
}

const bytes = await readFile(process.argv[2]);
if (!WebAssembly.validate(bytes)) throw new Error("Invalid WebAssembly module");

const module = await WebAssembly.compile(bytes);
const instance = await WebAssembly.instantiate(module, {
  "panda.math": math,
  panda: {
    print_decimal(lo, hi) {
      process.stdout.write(decimalText(lo, hi) + "\n");
    },
    stdin_size() {
      pending = readStdin();
      return pending?.length ?? -1;
    },
    stdin_copy(offset, length) {
      if (pending?.length !== length) throw new Error("No matching stdin read");
      const dest = new Uint8Array(instance.exports.memory.buffer, offset >>> 0, length);
      dest.set(pending);
      pending = null;
    },
    print(value) {
      if (typeof value !== "bigint") throw new Error("Expected an i64 argument");
      process.stdout.write(value.toString() + "\n");
    },
    print_float(bits) {
      const raw = new DataView(new ArrayBuffer(8));
      raw.setBigInt64(0, bits);
      const value = raw.getFloat64(0);
      let text = String(value);
      if (Object.is(value, -0)) text = "-0";
      if (!Number.isFinite(value)) text = text.replace("Infinity", "inf");
      if (text.includes("e")) {
        const [mantissa, exponent] = text.replace(/^-/, "").split("e");
        const digits = mantissa.replace(".", "");
        const point = 1 + Number(exponent);
        text = (value < 0 ? "-" : "") + (point <= 0
          ? "0." + "0".repeat(-point) + digits
          : digits.padEnd(point, "0"));
      }
      process.stdout.write(text + "\n");
    },
    print_text(offset, length) {
      const bytes = new Uint8Array(instance.exports.memory.buffer, offset >>> 0, length >>> 0);
      const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
      process.stdout.write(text + "\n");
    },
  },
});

const result = instance.exports._start();
if (result !== undefined && result !== 0) {
  const [section] = WebAssembly.Module.customSections(module, "panda.failures");
  const name = section && JSON.parse(new TextDecoder().decode(section))[result];
  if (typeof name !== "string") throw new Error("Unknown Panda failure tag");
  console.error("main failed: " + name);
  process.exitCode = 1;
}
