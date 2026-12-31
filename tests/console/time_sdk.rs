use super::Program;
use panda_lang::{Code, check, project::capabilities, trace};
use serde_json::json;

#[test]
fn utc_day_contracts_are_pure_and_link_only_the_required_functions() {
    for (name, linked) in [("unix_days", 1), ("weekday", 2)] {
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
            format!("use {id}\nfn day(_ ms: Int) -> Int\n  forbids HeapAlloc\n\n  {name}(ms)");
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
        writeln!(expected, "{days}\n{weekday}").unwrap();
    }
    Program::new(&source).verify(b"", &expected, None);
    for optimized in [false, true] {
        let mut output = Vec::new();
        let profile = trace(&source, "time.panda", optimized)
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
