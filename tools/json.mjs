// Independent implementation of the Panda JSON ABI. Object members
// retain their raw value slices. Only a single string token uses JSON.parse.
import { decimalText, floatText, pack } from "./decimal.mjs";

const decode = 10, encode = 11;
const limit = 16 * 1024 * 1024;
const number = /-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?/y;
const encoder = new TextEncoder();

// Avoid materializing up to six output bytes per control character if
// the encoded string cannot fit. Short strings need no preliminary scan.
function quoted(value, budget) {
  if (value.length * 6 + 2 > budget) {
    let remaining = budget - Buffer.byteLength(value) - 2;
    if (remaining < 0) return null;
    for (let i = 0; i < value.length; i++) {
      const c = value.charCodeAt(i);
      if (c === 34 || c === 92) remaining--;
      else if (c < 32) remaining -= c === 8 || c === 9 || c === 10 || c === 12 || c === 13 ? 1 : 5;
      if (remaining < 0) return null;
    }
  }
  return JSON.stringify(value);
}

class Invalid {
  constructor(path = "") { this.path = path; }
}

function keyPath(key) {
  if (Buffer.byteLength(key) > 128) return "[…]";
  return /^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) ? "." + key : "[" + JSON.stringify(key) + "]";
}

function decodeString(token) {
  if (token[0] !== '"') throw new Invalid();
  const plain = token.slice(1, -1);
  if (token.length >= 2 && token.endsWith('"') && !/["\\\x00-\x1f\ud800-\udfff]/u.test(plain)) {
    return plain;
  }
  let value;
  try { value = JSON.parse(token); }
  catch { throw new Invalid(); }
  if (/[\ud800-\udfff]/u.test(value)) throw new Invalid();
  return value;
}

function scan(source) {
  if (Buffer.byteLength(source) > limit) throw new Invalid();
  let pos = 0, items = 0;
  function space() {
    for (;;) {
      const c = source.charCodeAt(pos);
      if (c !== 32 && c !== 10 && c !== 13 && c !== 9) return;
      pos++;
    }
  }
  function take(s) {
    if (!source.startsWith(s, pos)) return false;
    pos += s.length;
    return true;
  }
  function string() {
    const start = pos;
    if (!take('"')) throw new Invalid();
    let special = false;
    while (pos < source.length) {
      const code = source.charCodeAt(pos++);
      if (code === 34) {
        return special ? decodeString(source.slice(start, pos)) : source.slice(start + 1, pos - 1);
      }
      if (code === 92) {
        special = true;
        pos++;
      } else if (code < 32) {
        throw new Invalid();
      } else if (code >= 0xd800 && code <= 0xdfff) {
        special = true;
      }
    }
    throw new Invalid();
  }
  function nested(depth, key) {
    try { value(depth + 1); }
    catch (e) {
      if (e instanceof Invalid) e.path = (typeof key === "number" ? "[" + key + "]" : keyPath(key)) + e.path;
      throw e;
    }
  }
  function value(depth) {
    if (++items > 65536 || depth > 64) throw new Invalid();
    if (take("{")) {
      const members = new Map();
      space();
      if (take("}")) return members;
      for (;;) {
        const key = string();
        space();
        if (members.has(key) || !take(":")) throw new Invalid(keyPath(key));
        space();
        const start = pos;
        nested(depth, key);
        // Nested objects only need the keys to detect duplicates.
        members.set(key, depth === 0 ? source.slice(start, pos) : null);
        space();
        if (take("}")) return members;
        if (!take(",")) throw new Invalid(keyPath(key));
        space();
      }
    }
    if (take("[")) {
      const entries = [];
      space();
      if (!take("]")) for (let i = 0; ; i++) {
        const start = pos;
        nested(depth, i);
        if (depth === 0) entries.push(source.slice(start, pos));
        space();
        if (take("]")) break;
        if (!take(",")) throw new Invalid("[" + i + "]");
        space();
      }
      return entries;
    } else if (source[pos] === '"') {
      string();
    } else if (!take("true") && !take("false") && !take("null")) {
      number.lastIndex = pos;
      if (!number.test(source)) throw new Invalid();
      pos = number.lastIndex;
    }
    return null;
  }
  space();
  const members = value(0);
  space();
  if (pos !== source.length) throw new Invalid();
  return members;
}

function exact(token) {
  const [base, exp = "0"] = token.split(/[eE]/);
  let digits = base.replace("-", "").replace(".", "").replace(/^0+/, "");
  if (!digits) return [0n, 0];
  const exponent = Number(exp);
  if (exponent < -2147483648 || exponent > 2147483647) throw new Invalid();
  const trailing = countZeroes(digits);
  let scale = (base.split(".")[1]?.length ?? 0) - exponent - trailing;
  digits = digits.slice(0, digits.length - trailing);
  if (digits.length > 34 || scale > 34 || digits.length - scale > 34) throw new Invalid();
  if (scale < 0) {
    digits += "0".repeat(-scale);
    scale = 0;
  }
  return [BigInt(digits) * (base.startsWith("-") ? -1n : 1n), scale];
}

function countZeroes(digits) {
  let end = digits.length - 1;
  while (digits[end] === "0") end--;
  return digits.length - 1 - end;
}

export function errorClass(tag) {
  return tag < 0 ? tag & 255 : tag;
}

export function codec(text, memory) {
  let cached, fields, pending, pendingBytes, shape, allowed;
  let decoded = [], encoded = [], size = 2;
  const paths = [], ids = new Map();
  const bits = new DataView(new ArrayBuffer(8));
  const suffix = tag => tag >= 0 ? "" : paths[(tag & 0x7fffffff) >>> 8] ?? "[…]";
  const tag = (kind, path) => {
    if (!path) return kind;
    let slot = ids.get(path);
    if (slot === undefined) {
      slot = paths.length;
      if (slot < 0x7fffff) {
        ids.set(path, slot);
        paths.push(path);
      }
    }
    return 0x80000000 | (slot << 8) | kind;
  };
  const scalar = n => [BigInt(n), 0n, 0];
  function string(value) {
    pendingBytes = Buffer.byteLength(value);
    if (pendingBytes > limit) throw new Invalid();
    pending = value;
    return scalar(pendingBytes);
  }
  function object(input) {
    if (input !== cached) {
      fields = scan(input);
      cached = input;
    }
    if (!(fields instanceof Map)) throw new Invalid();
    return fields;
  }
  function invoke(op, lo, hi, x, y) {
    if (op >= 6 && op <= 10) x = x.trim();
    if (op >= 6 && op <= 9 && op !== 7) {
      number.lastIndex = 0;
      if (!number.test(x) || number.lastIndex !== x.length) throw new Invalid();
    }
    switch (op) {
      case 1: case 2:
        fields = scan(x);
        cached = x;
        // A validating caller can keep the original Panda string.
        return lo === 1n ? scalar(0) : string(x);
      case 3: {
        if (y !== shape) {
          allowed = new Set(y === "" ? [] : y.split("|"));
          shape = y;
        }
        for (const key of object(x).keys()) if (!allowed.has(key)) throw new Invalid(keyPath(key));
        return scalar(0);
      }
      case 4: return string(object(x).get(y) ?? "");
      case 5: return string(x + y);
      case 6: {
        const integral = !/[.eE]/.test(x);
        if (integral && x.length > 20) throw new Invalid();
        const [n, scale] = integral ? [BigInt(x), 0] : exact(x);
        if (scale || BigInt.asIntN(64, n) !== n) throw new Invalid();
        return scalar(n);
      }
      case 7:
        if (x !== "true" && x !== "false") throw new Invalid();
        return scalar(x === "true");
      case 8:
        if (!Number.isFinite(Number(x))) throw new Invalid();
        bits.setFloat64(0, Number(x));
        return scalar(bits.getBigInt64(0));
      case 9: {
        const result = pack(...exact(x));
        if (result[2]) throw new Invalid();
        return result;
      }
      case 10: return string(decodeString(x));
      case 11: return string(String(lo));
      case 12: return string(lo ? "true" : "false");
      case 13:
        bits.setBigInt64(0, lo);
        if (!Number.isFinite(bits.getFloat64(0))) throw new Invalid();
        return string(floatText(bits.getFloat64(0)));
      case 14: return string(decimalText(lo, hi));
      case 15: {
        const token = quoted(x, limit);
        if (token === null) throw new Invalid();
        return string(token);
      }
      case 16: case 17: return scalar(tag(op === 16 ? decode : encode, keyPath(x) + suffix(Number(lo))));
      case 18: case 19: return string("$" + suffix(Number(lo)));
      case 20: case 21: case 24: {
        const raw = x === cached ? fields : scan(x);
        if (!Array.isArray(raw)) throw new Invalid();
        decoded = raw.map((token, i) => {
          if (op === 24) return token;
          try { return op === 20 ? invoke(6, 0n, 0n, token)[0] : decodeString(token); }
          catch (e) {
            if (e instanceof Invalid) e.path = "[" + i + "]" + e.path;
            throw e;
          }
        }).reverse();
        return scalar(decoded.length);
      }
      case 22: case 23: case 25: case 30: {
        const parts = encoded;
        const valid = size <= limit && parts.length === Number(lo);
        encoded = [];
        size = 2;
        if (!valid) throw new Invalid();
        return op === 30 ? string("{" + parts.join(",") + "}") : string("[" + parts.join(",") + "]");
      }
      case 26: case 27: return scalar(tag(op === 26 ? decode : encode, "[" + hi + "]" + suffix(Number(lo))));
      case 28: case 29: {
        const obj = object(x);
        decoded = [...(op === 28 ? obj.keys() : obj.values())].reverse();
        return scalar(decoded.length);
      }
      case 31: return scalar(x.trim() === "null" ? 1 : 0);
      default: throw new Error("Invalid JSON operation");
    }
  }
  return {
    invoke(op, lo, hi, a, b, c, d) {
      pending = null;
      try { return invoke(op, lo, hi, text(a, b), text(c, d)); }
      catch (error) {
        if (!(error instanceof Invalid)) throw error;
        const kind = op === 2 || op === 5 || (op >= 11 && op <= 15) || [22, 23, 25, 30].includes(op) ? encode : decode;
        return [0n, 0n, tag(kind, error.path)];
      }
    },
    next() {
      const item = decoded.pop();
      if (item === undefined) throw new Error("Missing JSON item");
      return typeof item === "string" ? string(item)[0] : item;
    },
    push(n, ptr, len) {
      if (size > limit) return;
      if (len > limit || encoded.length >= 65535) {
        size = limit + 1;
        return;
      }
      if (encoded.length) size++;
      const token = len === -1 ? String(n) : n === 1n ? text(ptr, len) : quoted(text(ptr, len), limit - size);
      if (token === null) {
        size = limit + 1;
        return;
      }
      size += Buffer.byteLength(token);
      if (size <= limit) encoded.push(token);
    },
    copy(offset, length) {
      if (pending == null || pendingBytes !== length) throw new Error("No matching JSON output");
      // Acquire the current buffer after the guest has allocated the result.
      // Encoding directly into it avoids a temporary Buffer per fragment.
      const dest = new Uint8Array(memory(), offset >>> 0, length);
      if (encoder.encodeInto(pending, dest).written !== length) throw new Error("Invalid JSON output length");
      pending = null;
    },
    describe(status, name) {
      return [decode, encode].includes(errorClass(status)) ? name + " at $" + suffix(status) : name;
    }
  };
}
