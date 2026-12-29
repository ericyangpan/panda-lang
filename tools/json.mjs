// Independent implementation of the Panda JSON scalar ABI. Object members
// retain their raw value slices. Only a single string token uses JSON.parse.
import { decimalText, floatText, pack } from "./decimal.mjs";

const decode = 10, encode = 11;
const limit = 16 * 1024 * 1024;
const number = /-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?/y;
const quoted = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
const whitespace = /[ \n\r\t]*/y;

class Invalid {
  constructor(path = "") { this.path = path; }
}

function keyPath(key) {
  if (Buffer.byteLength(key) > 128) return "[…]";
  return /^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) ? "." + key : "[" + JSON.stringify(key) + "]";
}

function scan(source) {
  if (Buffer.byteLength(source) > limit) throw new Invalid();
  let pos = 0, items = 0;
  function match(re) {
    re.lastIndex = pos;
    const result = re.exec(source);
    if (!result) throw new Invalid();
    pos = re.lastIndex;
    return result[0];
  }
  function take(s) {
    if (!source.startsWith(s, pos)) return false;
    pos += s.length;
    return true;
  }
  function string() {
    const value = JSON.parse(match(quoted));
    if (/[\ud800-\udfff]/u.test(value)) throw new Invalid();
    return value;
  }
  function nested(depth, path) {
    try { value(depth + 1); }
    catch (e) {
      if (e instanceof Invalid) e.path = path + e.path;
      throw e;
    }
  }
  function value(depth) {
    if (++items > 65536 || depth > 64) throw new Invalid();
    if (take("{")) {
      const members = new Map();
      match(whitespace);
      if (take("}")) return members;
      for (;;) {
        const key = string();
        match(whitespace);
        if (members.has(key) || !take(":")) throw new Invalid(keyPath(key));
        match(whitespace);
        const start = pos;
        nested(depth, keyPath(key));
        members.set(key, source.slice(start, pos));
        match(whitespace);
        if (take("}")) return members;
        if (!take(",")) throw new Invalid(keyPath(key));
        match(whitespace);
      }
    }
    if (take("[")) {
      match(whitespace);
      if (!take("]")) for (let i = 0; ; i++) {
        nested(depth, "[" + i + "]");
        match(whitespace);
        if (take("]")) break;
        if (!take(",")) throw new Invalid("[" + i + "]");
        match(whitespace);
      }
    } else if (source[pos] === '"') {
      string();
    } else if (!take("true") && !take("false") && !take("null")) {
      match(number);
    }
    return null;
  }
  match(whitespace);
  const members = value(0);
  match(whitespace);
  if (pos !== source.length) throw new Invalid();
  return members;
}

function exact(token) {
  const [base, exp = "0"] = token.split(/[eE]/);
  const exponent = Number(exp);
  if (exponent < -2147483648 || exponent > 2147483647) throw new Invalid();
  let digits = base.replace("-", "").replace(".", "").replace(/^0+/, "");
  if (!digits) return [0n, 0];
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
  let cached, fields, pending;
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
    if (Buffer.byteLength(value) > limit) throw new Invalid();
    pending = Buffer.from(value);
    return scalar(pending.length);
  }
  function object(input) {
    if (input !== cached) {
      fields = scan(input);
      cached = input;
    }
    if (!fields) throw new Invalid();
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
        return string(x);
      case 3: {
        const allowed = new Set(y.split("|"));
        for (const key of object(x).keys()) if (!allowed.has(key)) throw new Invalid(keyPath(key));
        return scalar(0);
      }
      case 4: return string(object(x).get(y) ?? "");
      case 5: return string(x + y);
      case 6: {
        const [n, scale] = exact(x);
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
      case 10: {
        quoted.lastIndex = 0;
        if (!quoted.test(x) || quoted.lastIndex !== x.length) throw new Invalid();
        const value = JSON.parse(x);
        if (/[\ud800-\udfff]/u.test(value)) throw new Invalid();
        return string(value);
      }
      case 11: return string(String(lo));
      case 12: return string(lo ? "true" : "false");
      case 13:
        bits.setBigInt64(0, lo);
        if (!Number.isFinite(bits.getFloat64(0))) throw new Invalid();
        return string(floatText(bits.getFloat64(0)));
      case 14: return string(decimalText(lo, hi));
      case 15: return string(JSON.stringify(x));
      case 16: case 17: return scalar(tag(op === 16 ? decode : encode, keyPath(x) + suffix(Number(lo))));
      case 18: case 19: return string("$" + suffix(Number(lo)));
      default: throw new Error("Invalid JSON operation");
    }
  }
  return {
    invoke(op, lo, hi, a, b, c, d) {
      pending = null;
      try { return invoke(op, lo, hi, text(a, b), text(c, d)); }
      catch (error) {
        if (!(error instanceof Invalid)) throw error;
        const kind = op === 2 || op === 5 || op >= 11 ? encode : decode;
        return [0n, 0n, tag(kind, error.path)];
      }
    },
    copy(offset, length) {
      if (pending?.length !== length) throw new Error("No matching JSON output");
      new Uint8Array(memory(), offset >>> 0, length).set(pending);
      pending = null;
    },
    describe(status, name) {
      return [decode, encode].includes(errorClass(status)) ? name + " at $" + suffix(status) : name;
    }
  };
}
