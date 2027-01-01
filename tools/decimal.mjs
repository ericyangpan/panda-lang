// Independent decimal implementation for Panda's Wasm math imports.
// Values are integer fractions. Only explicit binary conversions use Number.
const limit = 10n ** 34n;
const sign = 1n << 127n;
const mask = (1n << 113n) - 1n;
const overflow = 1, zero = 4, inexact = 5, precision = 6, nonfinite = 7;
const abs = n => n < 0n ? -n : n;
const power = d => 10n ** BigInt(d);
const error = tag => [0n, 0n, tag];

function decimal(lo, hi) {
  const raw = (BigInt.asUintN(64, hi) << 64n) | BigInt.asUintN(64, lo);
  const n = raw & mask;
  const d = Number((raw >> 113n) & 63n);
  if (n >= limit || d > 34 || (d && n % 10n === 0n) ||
      (raw & ~sign) !== (n | (BigInt(d) << 113n)) || (raw && !n)) {
    throw new Error("Invalid Decimal lanes");
  }
  return [(raw & sign) ? -n : n, d];
}

export function pack(n, scale, loss = precision) {
  if (abs(n) > (limit - 1n) * power(scale)) return error(overflow);
  while (scale && n % 10n === 0n) {
    n /= 10n;
    scale--;
  }
  if (abs(n) >= limit || scale > 34) return error(loss);
  const raw = abs(n) | (BigInt(scale) << 113n) | (n < 0n ? sign : 0n);
  return [BigInt.asIntN(64, raw), BigInt.asIntN(64, raw >> 64n), 0];
}

// The caller has checked the complete token, including the optional sign.
export function exactDecimal(token) {
  const [base, exp = "0"] = token.split(/[eE]/);
  let digits = base.replace(/^[+-]/, "").replace(".", "").replace(/^0+/, "");
  if (!digits) return [0n, 0];
  const exponent = Number(exp);
  if (exponent < -2147483648 || exponent > 2147483647) return null;
  const trailing = countZeroes(digits);
  let scale = (base.split(".")[1]?.length ?? 0) - exponent - trailing;
  digits = digits.slice(0, digits.length - trailing);
  if (digits.length > 34 || scale > 34 || digits.length - scale > 34) return null;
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

function nearest(x, y) {
  const q = x / y;
  const twice = 2n * abs(x % y);
  if (twice < abs(y) || (twice === abs(y) && q % 2n === 0n)) return q;
  return q + ((x < 0n) !== (y < 0n) ? -1n : 1n);
}

function policy(round) {
  if (round !== 0 && round !== 1) throw new Error("Invalid rounding policy");
  return round;
}

export function decimalText(lo, hi) {
  const [n, scale] = decimal(lo, hi);
  if (!scale) return n.toString();
  const digits = abs(n).toString().padStart(scale + 1, "0");
  return (n < 0n ? "-" : "") + digits.slice(0, -scale) + "." + digits.slice(-scale);
}

function binary(bits, round) {
  policy(round);
  const field = (bits >> 52n) & 2047n;
  if (field === 2047n) return error(nonfinite);
  const mantissa = (bits & ((1n << 52n) - 1n)) | (field ? 1n << 52n : 0n);
  const exponent = (field || 1n) - 1075n;
  const x = (bits < 0n ? -mantissa : mantissa) << (exponent > 0n ? exponent : 0n);
  const y = 1n << (exponent < 0n ? -exponent : 0n);
  const integral = abs(x) / y;
  if (integral >= limit) return error(overflow);
  const scale = integral ? 34 - integral.toString().length : 34;
  const scaled = x * power(scale);
  if (!round && scaled % y) return error(precision);
  return pack(nearest(scaled, y), scale);
}

export const math = {
  decimal_arithmetic(a, b, c, d, op, places) {
    if (op < 0 || op > 4 || places < 0 || places > 34) throw new Error("Invalid decimal operation");
    const [x, m] = decimal(a, b), [y, n] = decimal(c, d);
    if (op === 2) return pack(x * y, m + n);
    const u = x * power(n), v = y * power(m);
    if (op < 2) return pack(op ? u - v : u + v, m + n);
    if (!v) return error(zero);
    if (op === 4) return pack(nearest(u * power(places), v), places, inexact);
    if (abs(u) > (limit - 1n) * abs(v)) return error(overflow);
    const scaled = u * limit;
    return scaled % v ? error(inexact) : pack(scaled / v, 34, inexact);
  },
  decimal_compare(a, b, c, d) {
    const [x, m] = decimal(a, b), [y, n] = decimal(c, d);
    const diff = x * power(n) - y * power(m);
    return diff < 0n ? -1 : diff > 0n ? 1 : 0;
  },
  decimal_to_int(a, b, round) {
    const [x, scale] = decimal(a, b);
    const y = power(scale);
    const bound = 1n << 63n;
    if (!policy(round) && (x < -bound * y || x > (bound - 1n) * y)) return [0n, overflow];
    if (!round && x % y) return [0n, precision];
    const q = nearest(x, y);
    return q >= bound || q < -bound ? [0n, overflow] : [q, 0];
  },
  decimal_to_float(a, b, round) {
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, Number(decimalText(a, b)));
    const bits = view.getBigInt64(0);
    if (!policy(round)) {
      const [lo, hi, tag] = binary(bits, 0);
      if (tag || a !== lo || b !== hi) return [0n, precision];
    }
    return [bits, 0];
  },
  float_to_decimal: binary,
};

export function floatText(value) {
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
  return text;
}
