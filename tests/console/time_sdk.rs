use super::Program;
use panda_lang::{Code, check, project::capabilities, trace};
use serde_json::json;

#[test]
fn utc_day_contracts_are_pure_and_link_only_the_required_functions() {
    for (name, linked) in [
        ("unix_days", 1),
        ("weekday", 2),
        ("millis_of_day", 1),
        ("year", 6),
        ("month", 6),
        ("day", 6),
    ] {
        let id = format!("std.time.{name}");
        let catalog = capabilities(Some(&id));
        let item = &catalog.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(item["kind"], "function");
        assert_eq!(item["signature"], format!("{name}(_ millis: Int) -> Int"));
        assert_eq!(item["fails"], json!([]));
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));

        let source =
            format!("use {id}\nfn probe(_ ms: Int) -> Int\n  forbids HeapAlloc\n\n  {name}(ms)");
        let checked = check(&source).unwrap();
        assert!(checked.hosts.is_empty());
        assert_eq!(checked.functions.len(), linked + 1);
        for (call, code) in [
            (format!("{name}()"), Code::ARITY),
            (format!("{name}(millis: ms)"), Code::LABEL),
            (format!("{name}(1.0)"), Code::TYPE),
            (format!("try {name}(ms)"), Code::PROPAGATION),
            (format!("do {name}(ms)"), Code::PURE),
        ] {
            let invalid = source.replace(&format!("{name}(ms)"), &call);
            assert_eq!(check(&invalid).unwrap_err().code, code, "{call}");
        }
    }
}

fn verify_without_allocations(source: &str, expected: &str) {
    Program::new(source).verify(b"", expected, None);
    for optimized in [false, true] {
        let mut output = Vec::new();
        let profile = trace(source, "time.panda", optimized)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        for counter in [
            "allocations",
            "poolHits",
            "heapBytes",
            "copiedBytes",
            "retains",
        ] {
            assert_eq!(profile["memory"][counter], 0, "{counter}");
        }
    }
}

#[test]
fn utc_days_and_iso_weekdays_span_all_signed_milliseconds_on_all_hosts() {
    use std::fmt::Write;
    // A local function must not capture weekday's internal call.
    let mut source = String::from(
        r#"use std.time

fn unix_days(_ ms: Int) -> Int => 42

fn show(_ ms: Int)
  uses Console

  do print(time.unix_days(ms))
  do print(time.weekday(ms))
  do print(time.millis_of_day(ms))

fn main()
  uses Console

"#,
    );
    let mut expected = String::new();
    for (ms, days, weekday) in [
        (i64::MIN, -106_751_991_168_i64, 7),
        (-9_223_372_036_828_800_001, -106_751_991_168, 7),
        (-9_223_372_036_828_800_000, -106_751_991_167, 1),
        (-345_600_001, -5, 6),
        (-345_600_000, -4, 7),
        (-259_200_001, -4, 7),
        (-259_200_000, -3, 1),
        (-86_400_001, -2, 2),
        (-86_400_000, -1, 3),
        (-1, -1, 3),
        (0, 0, 4),
        (86_399_999, 0, 4),
        (86_400_000, 1, 5),
        (172_800_000, 2, 6),
        (259_200_000, 3, 7),
        (345_600_000, 4, 1),
        (951_827_696_789, 11_016, 2),
        (9_223_372_036_828_799_999, 106_751_991_166, 6),
        (9_223_372_036_828_800_000, 106_751_991_167, 7),
        (i64::MAX, 106_751_991_167, 7),
    ] {
        writeln!(source, "  do show({ms})").unwrap();
        writeln!(expected, "{days}\n{weekday}\n{}", ms.rem_euclid(86_400_000)).unwrap();
    }
    verify_without_allocations(&source, &expected);
}

#[test]
fn utc_day_arithmetic_checks_only_the_final_millisecond_range() {
    use std::fmt::Write;

    const DAY: i128 = 86_400_000;
    let mut source = String::from(
        r#"use std.time

fn compose_millis(_ days: Int, _ offset: Int) -> Int => 0

fn millis_of_day(_ ms: Int) -> Int => -1

fn join(_ days: Int, _ offset: Int)
  uses Console

  match time.from_unix_days(days, millis_of_day: offset)
    Ok(ms) -> do print(ms)
    Err(error) ->
      match error
        Bounds -> do print("Bounds")
        Overflow -> do print("Overflow")

fn shift(_ ms: Int, _ days: Int)
  uses Console

  match time.add_days(ms, days)
    Ok(result) -> do print(result)
    Err(Overflow) -> do print("Overflow")

fn main()
  uses Console

"#,
    );
    let mut expected = String::new();
    let narrow = |ms: i128| match i64::try_from(ms) {
        Ok(ms) => ms.to_string(),
        Err(_) => "Overflow".to_owned(),
    };
    // Midnight one day before the first representable midnight overflows,
    // but its last 25,975,808 milliseconds are representable.
    let (last, tail) = (i64::MAX / DAY as i64, i64::MAX % DAY as i64);
    let first = -last - 1;
    let head = DAY as i64 - tail - 1;
    for days in [i64::MIN, first - 1, first, -1, 0, last, last + 1, i64::MAX] {
        for offset in [
            i64::MIN,
            -1,
            0,
            tail,
            tail + 1,
            head - 1,
            head,
            86_399_999,
            86_400_000,
            i64::MAX,
        ] {
            writeln!(source, "  do join({days}, {offset})").unwrap();
            let want = if (0..86_400_000).contains(&offset) {
                narrow(i128::from(days) * DAY + i128::from(offset))
            } else {
                "Bounds".to_owned()
            };
            writeln!(expected, "{want}").unwrap();
        }
    }
    for ms in [i64::MIN, -1, 0, i64::MAX] {
        for days in [i64::MIN, first, -1, 0, 1, last + 1, i64::MAX] {
            writeln!(source, "  do shift({ms}, {days})").unwrap();
            let want = narrow(i128::from(ms) + DAY * i128::from(days));
            writeln!(expected, "{want}").unwrap();
        }
    }
    verify_without_allocations(&source, &expected);
}

#[test]
fn gregorian_dates_validate_components_before_checking_the_instant() {
    use std::fmt::Write;

    let mut source = String::from(
        r#"use std.time

fn leap_year?(_ year: Int) => false

fn calendar_part(_ ms: Int, _ field: Int) -> Int => -1

fn show(_ y: Int, _ m: Int, _ d: Int, _ offset: Int)
  uses Console

  match time.from_date(year: y, month: m, day: d, millis_of_day: offset)
    Ok(ms) ->
      do print(ms)
      do print(time.year(ms))
      do print(time.month(ms))
      do print(time.day(ms))
      do print(time.millis_of_day(ms))
    Err(error) ->
      match error
        Bounds -> do print("Bounds")
        Overflow -> do print("Overflow")

fn february(_ y: Int)
  uses Console

  do print(time.leap_year?(y))
  match time.days_in_month(year: y, month: 2)
    Ok(last) -> do print(last)
    Err(_) -> do print("invalid")

fn main()
  uses Console

"#,
    );
    let mut expected = String::new();
    for (year, last) in [
        (i64::MIN, 29),
        (-400, 29),
        (-100, 28),
        (-4, 29),
        (-1, 28),
        (0, 29),
        (1900, 28),
        (2000, 29),
        (2100, 28),
        (i64::MAX, 28),
    ] {
        writeln!(source, "  do february({year})").unwrap();
        writeln!(expected, "{}\n{last}", last == 29).unwrap();
    }
    for (year, month, day, offset, ms) in [
        (-292275055, 5, 16, 60424192, i64::MIN),
        (-400, 2, 29, 0, -74784902400000),
        (-1, 12, 31, 86399999, -62167219200001),
        (0, 1, 1, 0, -62167219200000),
        (0, 2, 29, 86399999, -62162035200001),
        (400, 2, 29, 0, -49539340800000),
        (1582, 10, 10, 0, -12219724800000),
        (1969, 12, 31, 86399999, -1),
        (1970, 1, 1, 0, 0),
        (2000, 2, 29, 45296789, 951827696789),
        (10000, 2, 29, 0, 253407398400000),
        (292278994, 8, 17, 25975807, i64::MAX),
    ] {
        writeln!(source, "  do show({year}, {month}, {day}, {offset})").unwrap();
        writeln!(expected, "{ms}\n{year}\n{month}\n{day}\n{offset}").unwrap();
    }
    for (year, month, day, offset, want) in [
        (i64::MIN, 0, 1, 0, "Bounds"),
        (i64::MAX, 13, 1, 0, "Bounds"),
        (-100, 2, 29, 0, "Bounds"),
        (1900, 2, 29, 0, "Bounds"),
        (2000, 2, 30, 0, "Bounds"),
        (2000, 4, 31, 0, "Bounds"),
        (2000, 12, 0, 0, "Bounds"),
        (i64::MIN, 1, 1, -1, "Bounds"),
        (i64::MAX, 1, 1, 86400000, "Bounds"),
        (i64::MIN, 1, 1, 0, "Overflow"),
        (i64::MAX, 12, 31, 0, "Overflow"),
        // Whole 365-day years still fit. Including leap days exceeds either limit.
        (i64::MIN / 365, 3, 1, 0, "Overflow"),
        (i64::MAX / 365, 3, 1, 0, "Overflow"),
        (-292275055, 5, 16, 60424191, "Overflow"),
        (292278994, 8, 17, 25975808, "Overflow"),
    ] {
        writeln!(source, "  do show({year}, {month}, {day}, {offset})").unwrap();
        writeln!(expected, "{want}").unwrap();
    }
    verify_without_allocations(&source, &expected);
}

#[test]
fn parse_utc_is_pure_and_reports_clock_errors() {
    let catalog = capabilities(Some("std.time.parse_utc"));
    let item = &catalog.json["symbols"][0];
    assert_eq!(item["name"], "std.time.parse_utc");
    assert_eq!(item["signature"], "parse_utc(_ arg1: String) -> Int");
    assert_eq!(item["fails"], json!(["std.time.ClockError"]));
    assert_eq!(item["uses"], json!([]));
    assert_eq!(item["forbids"], json!(["HeapAlloc"]));

    let source = r#"use std.time
  ClockError
  parse_utc

fn parse(_ s: String) -> Int
  fails ClockError
  forbids HeapAlloc

  try parse_utc(s)
"#;
    check(source).unwrap();
    for (call, code) in [
        ("try parse_utc(42)", Code::TYPE),
        ("try parse_utc(s: s)", Code::LABEL),
        ("try parse_utc()", Code::ARITY),
    ] {
        let invalid = source.replace("try parse_utc(s)", call);
        assert_eq!(check(&invalid).unwrap_err().code, code, "{call}");
    }
    let invalid = source.replace("  fails ClockError\n", "");
    assert_eq!(check(&invalid).unwrap_err().code, Code::PROPAGATION);
}

#[test]
fn parse_utc_accepts_only_formatted_unix_milliseconds_on_all_hosts() {
    let program = Program::new(
        r#"use std.time
use std.text

fn main()
  fails InputError, text.TextError, time.ClockError
  uses Console

  let stamps = try text.split(try do read_stdin(), by: "|")
  for stamp in stamps
    match time.parse_utc(stamp)
      Ok(ms) ->
        do print(ms)
        do print(try time.utc(ms))
      Err(_) -> do print("invalid")
  discard try time.parse_utc("1900-02-29T00:00:00.000Z")
"#,
    );
    let valid = [
        ("0000-01-01T00:00:00.000Z", -62167219200000_i64),
        ("0000-02-29T23:59:59.999Z", -62162035200001),
        ("0001-01-01T00:00:00.000Z", -62135596800000),
        ("0099-12-31T23:59:59.999Z", -59011459200001),
        ("0100-03-01T00:00:00.000Z", -59006361600000),
        ("0400-02-29T11:22:33.444Z", -49539299846556),
        ("1582-10-10T00:00:00.000Z", -12219724800000),
        ("1969-12-31T23:59:59.999Z", -1),
        ("1970-01-01T00:00:00.000Z", 0),
        ("1970-01-01T00:00:00.001Z", 1),
        ("2000-02-29T12:34:56.789Z", 951827696789),
        ("9999-12-31T23:59:59.999Z", 253402300799999),
    ];
    let invalid = [
        "",
        "-0001-01-01T00:00:00.000Z",
        "10000-01-01T00:00:00.000Z",
        "0100-02-29T00:00:00.000Z",
        "2000-02-30T00:00:00.000Z",
        "2001-02-29T00:00:00.000Z",
        "2100-02-29T00:00:00.000Z",
        "2000-04-31T00:00:00.000Z",
        "2000-00-01T00:00:00.000Z",
        "2000-13-01T00:00:00.000Z",
        "2000-01-00T00:00:00.000Z",
        "2000-01-32T00:00:00.000Z",
        "2000-01-01T24:00:00.000Z",
        "2000-01-01T00:60:00.000Z",
        "2016-12-31T23:59:60.000Z",
        "2000-1-01T00:00:00.000Z",
        "2000-01-01T00:00:00Z",
        "2000-01-01T00:00:00.00Z",
        "2000-01-01T00:00:00.0000Z",
        "2000-01-01T00:00:00.000",
        "2000-01-01T00:00:00.000+00:00",
        "2000-01-01T00:00:00.000z",
        "2000-01-01t00:00:00.000Z",
        "2000-01-01 00:00:00.000Z",
        "2000-01-01T00:00:00,000Z",
        "2000-+1-01T00:00:00.000Z",
        "2000-01-01T00:00:00.０00Z",
        "2000-01-01T00:00:00.00\0Z",
        "2000-01-01T00:00:00.000Z\n",
        " 2000-01-01T00:00:00.000Z",
    ];
    let mut stamps = vec![];
    let mut expected = String::new();
    for (stamp, ms) in valid {
        stamps.push(stamp);
        expected.push_str(&format!("{ms}\n{stamp}\n"));
    }
    stamps.extend(invalid);
    expected.push_str(&"invalid\n".repeat(invalid.len()));
    program.verify(
        stamps.join("|").as_bytes(),
        &expected,
        Some("std.time.ClockError"),
    );
}
