"""Check UTC timestamps, ISO weekdays and day arithmetic on three hosts against datetime."""

import argparse
import calendar
from datetime import datetime, timedelta
import os
from pathlib import Path
import random
import re
import subprocess
import tempfile


STAMP = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z")
EPOCH = datetime(1970, 1, 1)
MILLISECOND = timedelta(milliseconds=1)
DAY_MS = timedelta(days=1) // MILLISECOND
ERA = datetime(401, 1, 1) - datetime(1, 1, 1)
INVALID = b"ClockError\n"
# Probe both sides of the first and last representable UTC midnights.
LAST_MIDNIGHT = ((1 << 63) - 1) // DAY_MS * DAY_MS
OUTSIDE = (
    -(1 << 63), -LAST_MIDNIGHT - 1, -LAST_MIDNIGHT, -LAST_MIDNIGHT + 1,
    -62167219200001, 253402300800000,
    LAST_MIDNIGHT - 1, LAST_MIDNIGHT, LAST_MIDNIGHT + 1, (1 << 63) - 1,
)
PROGRAM = f"""use std.time
use std.text

fn show(_ ms: Int)
  fails Bounds, Overflow
  uses Console

  match time.utc(ms)
    Ok(stamp) -> do print(stamp)
    Err(time.ClockError) -> do print("ClockError")
  do print(time.unix_days(ms))
  do print(time.weekday(ms))
  let offset = time.millis_of_day(ms)
  do print(offset)
  match time.from_unix_days(time.unix_days(ms), millis_of_day: offset)
    Ok(value) -> do print(value)
    Err(_) -> do print("invalid")
  match time.add_days(ms, 1)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
  let y = time.year(ms)
  let m = time.month(ms)
  let d = time.day(ms)
  do print(y)
  do print(m)
  do print(d)
  do print(time.leap_year?(y))
  let last = try time.days_in_month(year: y, month: m)
  do print(last)
  do print(try time.from_date(year: y, month: m, day: d, millis_of_day: offset))
  match time.from_date(year: y, month: m, day: try (last + 1), millis_of_day: 0)
    Ok(_) -> do print("accepted invalid day")
    Err(error) ->
      match error
        Bounds -> ()
        Overflow -> do print("wrong error")

fn main()
  fails InputError, text.TextError, Bounds, Overflow
  uses Console

  for ms in [{", ".join(map(str, OUTSIDE))}]
    try do show(ms)
  let stamps = try text.split(try do read_stdin(), by: "|")
  for stamp in stamps
    match time.parse_utc(stamp)
      Ok(ms) ->
        do print(ms)
        try do show(ms)
      Err(time.ClockError) -> do print("ClockError")
"""


def day_results(ms, instant, year):
    days, offset = divmod(ms, DAY_MS)
    tomorrow = ms + DAY_MS
    if tomorrow >= 1 << 63:
        tomorrow = "Overflow"
    leap = str(calendar.isleap(year)).lower()
    last = calendar.monthrange(instant.year, instant.month)[1]
    return (f"{days}\n{instant.isoweekday()}\n{offset}\n{ms}\n{tomorrow}\n"
            f"{year}\n{instant.month}\n{instant.day}\n{leap}\n{last}\n{ms}\n").encode()


def expected(stamp):
    if not STAMP.fullmatch(stamp):
        return INVALID
    # datetime starts in year 1. Year 400 has the same calendar as year 0.
    zero = stamp.startswith("0000")
    try:
        instant = datetime.fromisoformat("0400" + stamp[4:-1] if zero else stamp[:-1])
    except ValueError:
        return INVALID
    delta = instant - EPOCH
    if zero:
        delta -= ERA
    ms = delta // MILLISECOND
    return f"{ms}\n{stamp}\n".encode() + day_results(ms, instant, int(stamp[:4]))


def outside_expected(ms):
    days = ms // DAY_MS
    # Each Gregorian era contains a whole number of weeks.
    eras, remainder = divmod(days, ERA.days)
    equivalent = EPOCH + timedelta(days=remainder)
    return INVALID + day_results(ms, equivalent, equivalent.year + 400 * eras)


def samples(smoke):
    years = (0, 1, 4, 99, 100, 399, 400, 1582, 1900, 1969, 1970, 2000, 2100, 2400, 9999)
    rng = random.Random(2101)
    for year in years if smoke else range(10000):
        yield f"{year:04}-01-01T00:00:00.000Z"
        yield f"{year:04}-02-29T23:59:59.999Z"
        yield f"{year:04}-03-01T00:00:00.000Z"
        yield f"{year:04}-12-31T23:59:59.999Z"
        if not smoke:
            month = rng.randint(1, 12)
            day = rng.randint(1, calendar.monthrange(year, month)[1])
            yield (f"{year:04}-{month:02}-{day:02}T{rng.randrange(24):02}:"
                   f"{rng.randrange(60):02}:{rng.randrange(60):02}.{rng.randrange(1000):03}Z")

        # All Gregorian month lengths and weekdays repeat every 400 years.
        if year >= 400:
            continue
        for month in range(1, 13):
            last = calendar.monthrange(year, month)[1]
            for day in (last, last + 1) if smoke else range(1, last + 2):
                yield f"{year:04}-{month:02}-{day:02}T23:59:59.999Z"

    for base in ("0000-01-01T00:00:00.000Z", "1969-12-31T23:59:59.999Z",
                 "1970-01-01T00:00:00.000Z", "9999-12-31T23:59:59.999Z"):
        for i in range(len(base) + 1):
            yield base[:i]
            for ch in ("", "+", "-", "0", "9", "Z", " ", "\n", "\0", "🐼", "９", "\ufeff"):
                yield base[:i] + ch + base[i + 1:]
                yield base[:i] + ch + base[i:]
    yield from (
        "1582-10-10T00:00:00.000Z", "1970-01-01T00:00:00.001Z", "2000-02-29T12:34:56.789Z",
        "-000001-12-31T23:59:59.999Z", "+010000-01-01T00:00:00.000Z",
        "2000-00-01T00:00:00.000Z", "2000-13-01T00:00:00.000Z", "2000-01-00T00:00:00.000Z",
        "2016-12-31T23:59:60.000Z", "2000-01-01T24:00:00.000Z", "1999-12-31T23:60:00.000Z",
        "1970-01-01T00:00:00.000+00:00", "1969-12-31T19:00:00.000-05:00",
        "1970-01-01t00:00:00.000Z", "1970-01-01T00:00:00.000z", "1970-01-01T00:00:00,000Z",
    )


def run(label, command, data=b"", env=None):
    try:
        result = subprocess.run(command, input=data, capture_output=True, env=env, timeout=120)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise SystemExit(f"{label}: {error}") from error
    if result.returncode or result.stderr:
        raise SystemExit(f"{label} exited {result.returncode}: {result.stderr[:1024]!r}")
    return result.stdout


def check(host, command, cases, zone):
    label = f"{host} TZ={zone}"
    env = dict(os.environ, TZ=zone)
    probes = [(f"{ms} ms", outside_expected(ms)) for ms in OUTSIDE]
    batch = 8192
    for start in range(0, len(cases), batch):
        chunk = cases[start:start + batch]
        data = "|".join(stamp for stamp, _ in chunk).encode()
        output = run(f"{label} batch at {start}", command, data, env)
        offset = 0
        for sample, want in probes + chunk:
            if not output.startswith(want, offset):
                got = b"".join(output[offset:offset + len(want) + 64].splitlines(True)[:want.count(b"\n")])
                raise SystemExit(f"{label} {sample!a}: expected {want!r}, got {got!r}")
            offset += len(want)
        if offset != len(output):
            raise SystemExit(f"{label} after {chunk[-1][0]!a}: extra output {output[offset:offset + 64]!r}")
    print(f"{label} passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--smoke", action="store_true", help="sample representative years only")
    args = parser.parse_args()
    cases = [(stamp, expected(stamp)) for stamp in sorted(set(samples(args.smoke)))]
    invalid = sum(want == INVALID for _, want in cases)
    print(f"{len(cases) - invalid} valid stamps, {invalid} invalid stamps, "
          f"{len(OUTSIDE)} out-of-range millisecond values", flush=True)
    runner = Path(__file__).resolve().with_name("run-wasm.mjs")
    with tempfile.TemporaryDirectory(prefix="panda-time-") as work:
        source = Path(work, "clock.panda")
        source.write_bytes(PROGRAM.encode())
        wasm = source.with_suffix(".wasm")
        native = source.with_suffix(".exe" if os.name == "nt" else "")
        for target, path in (("wasm", wasm), ("native", native)):
            run(f"build {target}", [args.panda, "build", source, "--target", target, "-o", path])
        commands = {"embedded": [args.panda, "run", source], "node": ["node", runner, wasm],
                    "native": [native]}
        for host, command in commands.items():
            for zone in ("Pacific/Kiritimati", "America/Los_Angeles"):
                check(host, command, cases, zone)


if __name__ == "__main__":
    main()
