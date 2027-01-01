// Independent Wasm adapter for the named standard library imports.
import { spawnSync } from "node:child_process";
import { lstatSync, opendirSync, realpathSync } from "node:fs";
import { isUtf8 } from "node:buffer";
import { decimalText, exactDecimal, floatText, pack } from "./decimal.mjs";

const limit = 16 * 1024 * 1024;
const maxItems = 65535;
const numericToken = /^[+-]?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$/;
const file = 8, textError = 12, envError = 13, clockError = 14, pathError = 15;
const fail = code => [0n, code];
const number = n => [BigInt(n), 0];
const order = (x, y) => Buffer.compare(Buffer.from(x), Buffer.from(y));
const slash = c => c === "/" || c === "\\";
const bits = new DataView(new ArrayBuffer(8));
function float(n) {
  bits.setBigInt64(0, n);
  return bits.getFloat64(0);
}

// Use Unicode White_Space consistently, including U+0085 and excluding U+FEFF.
const whitespace = /\p{White_Space}/u;
function trim(x, start, end) {
  let a = 0, b = x.length;
  if (start) while (a < b && whitespace.test(x[a])) a++;
  if (end) while (b > a && whitespace.test(x[b - 1])) b--;
  return x.slice(a, b);
}

function split(input, separator, lines) {
  if (!separator) return fail(textError);
  const parts = [];
  let start = 0, remaining = limit;
  for (;;) {
    const end = input.indexOf(separator, start);
    if (end < 0 && lines && start === input.length) break;
    if (parts.length >= maxItems) return fail(textError);
    let stop = end < 0 ? input.length : end;
    if (lines && end > start && input[end - 1] === "\r") stop--;
    const value = input.slice(start, stop);
    remaining -= Buffer.byteLength(value);
    if (remaining < 0) return fail(textError);
    parts.push(value);
    if (end < 0) break;
    start = end + separator.length;
  }
  return parts;
}

function replace(x, y, z) {
  if (!y) return fail(textError);
  const growth = Buffer.byteLength(z) - Buffer.byteLength(y);
  let size = Buffer.byteLength(x);
  // An oversized literal may shrink to a valid result.
  if (growth > 0 || (growth < 0 && size > limit)) {
    for (let i = x.indexOf(y); i >= 0; i = x.indexOf(y, i + y.length)) {
      size += growth;
      if (growth > 0 && size > limit) return fail(textError);
      if (growth < 0 && size <= limit) break;
    }
  }
  if (size > limit) return fail(textError);
  // A replacement is literal, even if it contains dollar signs.
  return x.replaceAll(y, () => z);
}

function replaceOne(x, y, z, last) {
  if (!y) return fail(textError);
  const at = last ? x.lastIndexOf(y) : x.indexOf(y);
  let size = Buffer.byteLength(x);
  if (at >= 0) size += Buffer.byteLength(z) - Buffer.byteLength(y);
  if (size > limit) return fail(textError);
  return at < 0 ? x : x.slice(0, at) + z + x.slice(at + y.length);
}

function parseIntRadix(x, base) {
  if (base < 2n || base > 36n) return fail(textError);
  const negative = x[0] === "-";
  let i = negative || x[0] === "+" ? 1 : 0;
  if (i === x.length) return fail(textError);
  // Skip padding before accumulating at most 64 significant binary digits.
  while (x[i] === "0") i++;
  const max = negative ? 9223372036854775808n : 9223372036854775807n;
  let value = 0n;
  for (; i < x.length; i++) {
    const c = x.charCodeAt(i);
    let digit;
    if (c >= 48 && c <= 57) digit = c - 48;
    else if (c >= 65 && c <= 90) digit = c - 65 + 10;
    else if (c >= 97 && c <= 122) digit = c - 97 + 10;
    else return fail(textError);
    if (digit >= base) return fail(textError);
    value = value * base + BigInt(digit);
    if (value > max) return fail(textError);
  }
  return number(negative ? -value : value);
}

function pathParts(path) {
  let end = path.length;
  while (end && slash(path[end - 1])) end--;
  const name = path.slice(0, end);
  const cut = Math.max(name.lastIndexOf("/"), name.lastIndexOf("\\"));
  return [name.slice(cut + 1), path.slice(0, Math.max(cut, slash(path[0]) ? 1 : 0))];
}

function splitExtension(name) {
  const dot = name.lastIndexOf(".");
  return dot > 0 && name !== ".." ? [name.slice(0, dot), name.slice(dot + 1)] : [name, ""];
}

const reservedDrivePrefix = part => /^[\x00-\x7f]:/.test(part);
const driveLength = path => /^[A-Za-z]:/.test(path) ? 2 : 0;
const invalidName = name => !name || name === "." || name === "..";

function normalizePath(path) {
  if (Buffer.byteLength(path) > limit || path.includes("\0")) return fail(pathError);
  const drive = driveLength(path);
  // Reuse the UTF-8 bytes, keeping a path with millions of short components
  // bounded by its byte count. Writes never pass the next unread component.
  const bytes = Buffer.from(path);
  const separator = 47, backslash = 92, period = 46, question = 63;
  for (let i = 0; i < bytes.length; i++) if (bytes[i] === backslash) bytes[i] = separator;
  let cursor = drive;
  while (bytes[cursor] === separator) cursor++;
  const rooted = cursor > drive;
  let uncNames = !drive && cursor === 2 && cursor < bytes.length ? 2 : 0;
  let size = uncNames ? 2 : drive + Number(rooted);
  let floor = size;
  while (cursor < bytes.length) {
    const start = cursor;
    const slashAt = bytes.indexOf(separator, start);
    const end = slashAt < 0 ? bytes.length : slashAt;
    cursor = end;
    while (bytes[cursor] === separator) cursor++;
    const dot = end === start + 1 && bytes[start] === period;
    const parent = end === start + 2 && bytes[start] === period && bytes[start + 1] === period;
    if (uncNames) {
      const device = uncNames === 2 && end === start + 1 && bytes[start] === question;
      if (dot || parent || device) return fail(pathError);
    } else if (dot) {
      continue;
    } else if (parent) {
      if (size > floor) {
        while (size > floor && bytes[size - 1] !== separator) size--;
        if (size > floor) size--;
        continue;
      }
      if (rooted) continue;
    }
    if (size > drive && bytes[size - 1] !== separator) bytes[size++] = separator;
    if (size !== start) bytes.copyWithin(size, start, end);
    size += end - start;
    if (uncNames || parent) floor = size;
    if (uncNames) uncNames--;
  }
  if (uncNames) return fail(pathError);
  const normalized = bytes.toString("utf8", 0, size) || ".";
  return !drive && driveLength(normalized) ? "./" + normalized : normalized;
}

function editPath(path, replacement, part) {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  const prefix = path.slice(0, cut), name = path.slice(cut);
  if (invalidName(name) || path.includes("\0") || /[\0\/\\]/.test(replacement)) return fail(pathError);
  let base = replacement, dot = "", suffix = "";
  if (part === "extension") {
    [base] = splitExtension(name);
    if (replacement.includes(".") || (!replacement && invalidName(base))) return fail(pathError);
    if (replacement) dot = ".";
    suffix = replacement;
  } else {
    if (invalidName(replacement) || reservedDrivePrefix(replacement)) return fail(pathError);
    if (part === "stem") suffix = name.slice(splitExtension(name)[0].length);
  }
  if (Buffer.byteLength(prefix) + Buffer.byteLength(base) + dot.length + Buffer.byteLength(suffix) > limit) return fail(pathError);
  return prefix + base + dot + suffix;
}

function list(path, grants) {
  if (path !== grants.get("--allow-list")) return fail(file);
  let dir;
  try {
    if (!lstatSync(path).isDirectory()) return fail(file);
    dir = opendirSync(path, { encoding: "buffer" });
    const names = [];
    let size = 0;
    for (let e; (e = dir.readSync());) {
      const name = Buffer.from(e.name);
      size += name.length;
      if (!isUtf8(name) || size > limit || names.length >= maxItems) return fail(file);
      names.push(name);
    }
    return names.sort(Buffer.compare).map(b => b.toString());
  } catch {
    return fail(file);
  } finally {
    dir?.closeSync();
  }
}

export function standard(text, memory, grants, args) {
  let pending, parts = [], items = [], size = 0;
  const string = s => {
    pending = Buffer.from(s);
    return number(pending.length);
  };
  const native = (digest, name, integer) => {
    const file = grants.get("--allow-native");
    const windows = process.platform === "win32";
    try {
      if (!file || !lstatSync(file).isFile() || (windows && !file.toLowerCase().endsWith(".exe")) ||
          !/^[0-9a-f]{64}$/.test(digest) || !/^[A-Za-z0-9_]{1,64}$/.test(name) ||
          parts.length > 16 || size > limit) return fail(16);
      const payload = Buffer.alloc(size + 4 * parts.length);
      let p = 0;
      for (const s of parts) {
        p = payload.writeUInt32LE(Buffer.byteLength(s), p);
        p += payload.write(s, p);
      }
      const header = Buffer.from("PANDA1 " + digest + " " + name + "\n");
      const result = spawnSync(realpathSync(file), ["--panda-call",digest,name], {
        env: windows ? {SystemRoot: process.env.SystemRoot} : {}, windowsHide: true,
        timeout: 10000, killSignal: "SIGKILL", maxBuffer: limit + header.length, input: payload
      });
      if (result.error || result.status !== 0 || result.stdout.length > limit + header.length ||
          !result.stdout.subarray(0, header.length).equals(header) || !isUtf8(result.stdout)) return fail(16);
      const output = result.stdout.toString("utf8", header.length);
      if (!integer) return output;
      if (output.length > 20 || !/^-?[0-9]+$/.test(output)) return fail(16);
      const value = BigInt(output);
      return String(value) === output && BigInt.asIntN(64, value) === value ? number(value) : fail(16);
    } catch {
      return fail(16);
    } finally {
      parts = [];
      size = 0;
    }
  };
  const functions = {
    // This one-shot host has no active server request.
    "std.http.method": () => fail(17),
    "std.http.target": () => fail(17),
    "std.http.body": () => fail(17),
    "std.http.respond": () => fail(17),
    "std.ffi.int": (x,y) => native(x,y,true),
    "std.ffi.string": (x,y) => native(x,y,false),
    "std.env.args": () => args,
    "std.env.value": x => {
      if (x !== grants.get("--allow-env") || !x || /[\x00=]/.test(x) || !Object.hasOwn(process.env, x)) return fail(envError);
      const value = process.env[x];
      return Buffer.byteLength(value) <= limit ? value : fail(envError);
    },
    "std.time.unix_millis": () => grants.has("--allow-clock") ? number(Date.now()) : fail(clockError),
    "std.time.utc": (_, y, z, n) => {
      if (n < -62167219200000n || n > 253402300799999n) return fail(clockError);
      return new Date(Number(n)).toISOString();
    },
    "std.time.parse_utc": x => {
      if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(x)) return fail(clockError);
      // ISO input preserves years 0000–0099. Round-trip to reject calendar rollovers.
      const ms = Date.parse(x);
      return Number.isFinite(ms) && new Date(ms).toISOString() === x ? number(ms) : fail(clockError);
    },
    "std.fs.size": x => {
      if (!grants.get("--allow-read")?.has(x)) return fail(file);
      try {
        const s = lstatSync(x, { bigint: true });
        return s.isFile() && s.size <= 9223372036854775807n ? number(s.size) : fail(file);
      } catch {
        return fail(file);
      }
    },
    "std.fs.list": x => list(x, grants),
    "std.text.trim": x => trim(x, true, true),
    "std.text.trim_start": x => trim(x, true, false),
    "std.text.trim_end": x => trim(x, false, true),
    "std.text.blank?": x => number(!/\P{White_Space}/u.test(x)),
    "std.text.ascii?": x => number(!/[^\x00-\x7F]/.test(x)),
    "std.text.lines": x => split(x, "\n", true),
    "std.text.split": (x,y) => split(x,y,false),
    "std.text.join": x => {
      const valid = size + Buffer.byteLength(x) * Math.max(parts.length - 1, 0) <= limit;
      const result = valid ? parts.join(x) : fail(textError);
      parts = [];
      size = 0;
      return result;
    },
    "std.text.concat": (x,y) => Buffer.byteLength(x) + Buffer.byteLength(y) > limit ? fail(textError) : x + y,
    "std.text.replace": replace,
    "std.text.replace_first": (x,y,z) => replaceOne(x,y,z,false),
    "std.text.replace_last": (x,y,z) => replaceOne(x,y,z,true),
    "std.text.count": (x,y) => {
      if (!y) return fail(textError);
      let count = 0;
      for (let i = x.indexOf(y); i >= 0; i = x.indexOf(y, i + y.length)) count++;
      return number(count);
    },
    "std.text.repeat": (x,_y,_z,_a,times) => {
      if (times < 0n) return fail(textError);
      if (!x) return "";
      if (BigInt(Buffer.byteLength(x)) * times > BigInt(limit)) return fail(textError);
      return x.repeat(Number(times));
    },
    "std.text.starts_with?": (x,y) => number(x.startsWith(y)),
    "std.text.ends_with?": (x,y) => number(x.endsWith(y)),
    "std.text.remove_prefix": (x,y) => x.startsWith(y) ? x.slice(y.length) : x,
    "std.text.remove_suffix": (x,y) => x.endsWith(y) ? x.slice(0, x.length - y.length) : x,
    "std.text.lower_ascii": x => x.replace(/[A-Z]/g, c => c.toLowerCase()),
    "std.text.upper_ascii": x => x.replace(/[a-z]/g, c => c.toUpperCase()),
    "std.text.compare": (x,y) => number(order(x,y)),
    "std.text.parse_float": x => {
      if (x.length > limit || !numericToken.test(x)) return fail(textError);
      const value = Number(x);
      if (!Number.isFinite(value)) return fail(textError);
      bits.setFloat64(0, value);
      return number(bits.getBigInt64(0));
    },
    "std.text.parse_int": x => {
      if (!/^[+-]?[0-9]+$/.test(x)) return fail(textError);
      const digits = x.replace(/^[+-]?0*/, "");
      if (digits.length > 19) return fail(textError);
      const value = BigInt(digits) * (x[0] === "-" ? -1n : 1n);
      return BigInt.asIntN(64, value) === value ? number(value) : fail(textError);
    },
    "std.text.parse_int_radix": (x,_y,_z,_a,base) => parseIntRadix(x,base),
    "std.text.from_int": (x,y,z,a) => String(a),
    "std.text.from_int_radix": (_x,_y,_z,a,base) =>
      base < 2n || base > 36n ? fail(textError) : a.toString(Number(base)),
    "std.text.from_float": (x,y,z,a) => floatText(float(a)),
    "std.text.from_decimal": (x,y,z,a,b) => decimalText(a,b),
    "std.path.name": x => pathParts(x)[0],
    "std.path.parent": x => pathParts(x)[1],
    "std.path.stem": x => splitExtension(pathParts(x)[0])[0],
    "std.path.extension": x => splitExtension(pathParts(x)[0])[1],
    "std.path.with_name": (x,y) => editPath(x, y, "name"),
    "std.path.with_stem": (x,y) => editPath(x, y, "stem"),
    "std.path.with_extension": (x,y) => editPath(x, y, "extension"),
    "std.path.absolute?": x => number(slash(x[driveLength(x)])),
    "std.path.normalize": normalizePath,
    "std.path.join": (x,y) => {
      const separator = x && !slash(x.at(-1)) ? "/" : "";
      if (!y || x.includes("\0") || y.includes("\0") || slash(y[0]) || reservedDrivePrefix(y) ||
          Buffer.byteLength(x) + Buffer.byteLength(y) + separator.length > limit) return fail(pathError);
      return (x + separator + y).replaceAll("\\", "/");
    },
    "std.math.sqrt": (x,y,z,a) => {
      const value = Math.sqrt(float(a));
      if (!Number.isFinite(value)) return fail(7);
      bits.setFloat64(0,value);
      return number(bits.getBigInt64(0));
    },
  };
  const adapter = {
    "std.text.parse_decimal"(p, n) {
      if ((n >>> 0) > limit) return [0n, 0n, textError];
      const x = text(p, n);
      const value = numericToken.test(x) && exactDecimal(x);
      return value ? pack(...value) : [0n, 0n, textError];
    },
    "std.text.from_utf8"(_, _b, p, n) {
      const view = new Uint8Array(memory(), p >>> 0, n >>> 0);
      if (view.length > limit || !isUtf8(view)) return fail(textError);
      pending = Buffer.from(view);
      return number(pending.length);
    },
    copy(p, n) {
      if (pending?.length !== n) throw new Error("Invalid standard library transfer");
      new Uint8Array(memory(), p >>> 0, n).set(pending);
      pending = null;
    },
    next() { return string(items.pop())[0]; },
    push(_, p, n) {
      if (size > limit) return;
      size += n;
      if (parts.length === maxItems) size = limit + 1;
      if (size <= limit) parts.push(text(p, n));
    },
  };
  for (const [name, fn] of Object.entries(functions)) {
    adapter[name] = (a,b,p,n,q,m,r,k) => {
      const result = fn(n ? text(p,n) : "",m ? text(q,m) : "",k ? text(r,k) : "",a,b);
      if (typeof result === "string") return string(result);
      if (typeof result[0] === "bigint") return result;
      items = result.slice().reverse();
      return number(items.length);
    };
  }
  return adapter;
}
