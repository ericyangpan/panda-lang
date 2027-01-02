// Independent host. Run with node tools/run-wasm.mjs path/to/program.wasm
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import {
  closeSync, constants, fstatSync, fsyncSync, linkSync, lstatSync, openSync,
  readSync, unlinkSync, writeFileSync,
} from "node:fs";
import { dirname, join, sep } from "node:path";
import { isUtf8 } from "node:buffer";
import { isatty } from "node:tty";
import { decimalText, floatText, math } from "./decimal.mjs";
import { codec, errorClass } from "./json.mjs";
import { standard } from "./standard.mjs";

const inputLimit = 16 * 1024 * 1024;
let pending;

// Whole-stream and line reads share one cursor. Only a validated line
// crosses into Wasm. Empty lines, EOF and malformed input stay distinct.
let buffered = Buffer.alloc(0);

function readLine() {
  const parts = [];
  let length = 0;
  let terminated = false;
  for (;;) {
    if (!buffered.length) {
      flushOutput();
      const chunk = Buffer.allocUnsafe(65536);
      let n;
      try {
        n = readSync(0, chunk, 0, chunk.length, null);
      } catch (error) {
        if (error.code === "EINTR") continue;
        return null;
      }
      if (n === 0) {
        if (!length) return undefined;
        break;
      }
      buffered = chunk.subarray(0, n);
    }
    const end = buffered.indexOf(10);
    const bytes = end < 0 ? buffered : buffered.subarray(0, end);
    buffered = buffered.subarray(bytes.length + (end < 0 ? 0 : 1));
    length += bytes.length;
    // Drain oversized lines in bounded space.
    if (length <= inputLimit + 1) parts.push(bytes);
    if (end >= 0) {
      terminated = true;
      break;
    }
  }
  if (length > inputLimit + 1) return null;
  let line = parts.length === 1 ? parts[0] : Buffer.concat(parts, length);
  if (terminated && line.at(-1) === 13) line = line.subarray(0, -1);
  return line.length <= inputLimit && isUtf8(line) ? line : null;
}

function readBytes(fd, prefix = Buffer.alloc(0)) {
  const chunks = [prefix];
  let length = prefix.length;
  let chunk = Buffer.allocUnsafe(65536);
  let filled = 0;
  while (length <= inputLimit) {
    let n;
    try {
      const available = Math.min(chunk.length - filled, inputLimit + 1 - length);
      n = readSync(fd, chunk, filled, available, null);
    } catch (error) {
      if (error.code === "EINTR") continue;
      return null;
    }
    if (n === 0) {
      chunks.push(chunk.subarray(0, filled));
      return Buffer.concat(chunks, length);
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

function checkedText(bytes) {
  return bytes && isUtf8(bytes) ? bytes : null;
}

function usage() {
  console.error("Usage: node tools/run-wasm.mjs <file.wasm> [--allow-read <path>]... [--allow-create <path>] [--allow-http <url> | --mock-network <response>] [--allow-native <adapter>] [--allow-list <path>] [--allow-env <name>] [--allow-clock] [-- <arguments>...]");
  process.exit(2);
}

if (process.argv.length < 3) usage();
const grants = new Map();
let args = [];
for (let i = 3; i < process.argv.length; i += 2) {
  const [key, value] = process.argv.slice(i, i + 2);
  if (key === "--") {
    args = process.argv.slice(i+1);
    if (args.length > 65535 || args.reduce((n,s) => n+Buffer.byteLength(s),0) > inputLimit) usage();
    break;
  }
  if (key === "--allow-clock" && !grants.has(key)) {
    grants.set(key,true);
    i--;
    continue;
  }
  if (!value || value.startsWith("-")) usage();
  if (key === "--allow-read") {
    const paths = grants.get(key) ?? new Set();
    if (paths.has(value)) usage();
    grants.set(key, paths.add(value));
    continue;
  }
  if (!["--allow-create", "--allow-native", "--allow-http", "--mock-network", "--allow-list", "--allow-env"].includes(key) || grants.has(key)) usage();
  grants.set(key, value);
}

const http = grants.get("--allow-http");
if (http && (grants.has("--mock-network") || !validUrl(http))) usage();

function validUrl(url) {
  const match = /^https?:\/\/([^/?]+)/.exec(url);
  return match && !/[@%]/.test(match[1]) && url.length <= 8192 &&
    !/[\\#]/.test(url) && !/[^\x21-\x7e]/.test(url);
}

function networkGrant(requested) {
  const response = grants.get("--mock-network");
  if (response) return Buffer.byteLength(response) <= inputLimit ? Buffer.from(response) : null;
  if (!http || requested !== http) return null;
  const windows = process.platform === "win32";
  const curl = windows ? join(process.env.SystemRoot, "System32", "curl.exe") : "/usr/bin/curl";
  const result = spawnSync(curl, [
    "--disable", "--silent", "--globoff", "--path-as-is", "--proto", "=http,https",
    "--noproxy", "*", "--connect-timeout", "4", "--max-time", "10",
    "--max-filesize", String(inputLimit), "--write-out", "\n%{http_code}", "--url", requested
  ], { env: windows ? {SystemRoot: process.env.SystemRoot} : {}, maxBuffer: inputLimit+4,
       timeout: 12000, windowsHide: true });
  const data = result.stdout;
  if (result.error || result.status !== 0 || data.length < 4 || data.length > inputLimit + 4 ||
      !/^\n2[0-9]{2}$/.test(data.subarray(-4).toString("latin1")) || !isUtf8(data)) return null;
  return data.subarray(0,-4);
}

function readFileGrant(path) {
  if (!grants.get("--allow-read")?.has(path)) return null;
  let fd;
  try {
    const before = lstatSync(path, { bigint: true });
    if (!before.isFile() || before.size > inputLimit) return null;
    fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const after = fstatSync(fd, { bigint: true });
    if (!after.isFile() || before.dev !== after.dev || before.ino !== after.ino) return null;
    return readBytes(fd);
  } catch {
    return null;
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

let stagedFiles = 0;
function createFileGrant(requested, bytes) {
  if (requested !== grants.get("--allow-create") || bytes.length > inputLimit) return 1;
  for (let attempt = 0; attempt < 32; attempt++) {
    const stage = dirname(requested) + sep + `.panda-create-${process.pid}-${stagedFiles++}`;
    if (stage === requested) continue;
    let fd;
    try {
      fd = openSync(stage, "wx", 0o600);
    } catch (e) {
      if (e.code === "EEXIST") continue;
      return 1;
    }
    try {
      try {
        writeFileSync(fd, bytes);
        fsyncSync(fd);
      } finally {
        closeSync(fd);
      }
      linkSync(stage, requested);
      return 0;
    } catch {
      return 1;
    } finally {
      try { unlinkSync(stage); } catch { /* The published entry owns its data. */ }
    }
  }
  return 1;
}

const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
function text(offset, length) {
  const buffer = instance.exports.memory.buffer;
  if (length === 0 && (offset >>> 0) <= buffer.byteLength) return "";
  return decoder.decode(new Uint8Array(buffer, offset >>> 0, length >>> 0));
}

function copy(offset, length) {
  if (pending?.length !== length) throw new Error("No matching input read");
  const dest = new Uint8Array(instance.exports.memory.buffer, offset >>> 0, length);
  dest.set(pending);
  pending = null;
}

// A synchronous input import can block the event loop. Drain replies
// synchronously before reading more bytes, even midway through a line.
const output = Buffer.allocUnsafe(isatty(1) ? 0 : 64 * 1024);
let used = 0;

function flushOutput() {
  if (!used) return;
  const bytes = output.subarray(0, used);
  used = 0;
  writeFileSync(1, bytes);
}

function printLine(value) {
  const size = Buffer.byteLength(value);
  if (size >= output.length) {
    flushOutput();
    writeFileSync(1, value + "\n");
    return;
  }
  if (used + size + 1 > output.length) flushOutput();
  used += output.write(value, used);
  output[used++] = 10;
}

const bytes = await readFile(process.argv[2]);
if (!WebAssembly.validate(bytes)) throw new Error("Invalid WebAssembly module");

const module = await WebAssembly.compile(bytes);
const json = codec(text, () => instance.exports.memory.buffer);
export const instance = await WebAssembly.instantiate(module, {
  "panda.std": standard(text, () => instance.exports.memory.buffer, grants, args),
  "panda.json": json,
  "panda.math": math,
  panda: {
    print_decimal(lo, hi) {
      printLine(decimalText(lo, hi));
    },
    stdin_size() {
      flushOutput();
      const input = buffered;
      buffered = Buffer.alloc(0);
      pending = checkedText(readBytes(0, input));
      return pending?.length ?? -1;
    },
    stdin_line_size() {
      pending = readLine();
      if (pending === undefined) return -2;
      return pending?.length ?? -1;
    },
    stdin_copy: copy,
    text_copy: copy,
    bytes_copy: copy,
    file_create(path, size, offset, length) {
      const bytes = new Uint8Array(instance.exports.memory.buffer, offset >>> 0, length >>> 0);
      return createFileGrant(text(path, size), bytes);
    },
    file_read(offset, length) {
      pending = checkedText(readFileGrant(text(offset, length)));
      return pending?.length ?? -1;
    },
    file_read_bytes(offset, length) {
      pending = readFileGrant(text(offset, length));
      return pending?.length ?? -1;
    },
    network_request(offset, length) {
      pending = networkGrant(text(offset, length));
      return pending?.length ?? -1;
    },
    print(value) {
      if (typeof value !== "bigint") throw new Error("Expected an i64 argument");
      printLine(value.toString());
    },
    print_float(bits) {
      const raw = new DataView(new ArrayBuffer(8));
      raw.setBigInt64(0, bits);
      const value = raw.getFloat64(0);
      printLine(floatText(value));
    },
    print_text(offset, length) {
      printLine(text(offset, length));
    },
  },
});

let result;
try {
  result = instance.exports._start();
} finally {
  flushOutput();
}
if (result !== undefined && result !== 0) {
  const [section] = WebAssembly.Module.customSections(module, "panda.failures");
  const name = section && JSON.parse(new TextDecoder().decode(section))[errorClass(result)];
  if (typeof name !== "string") throw new Error("Unknown Panda failure tag");
  console.error("main failed: " + json.describe(result, name));
  process.exitCode = 1;
}
