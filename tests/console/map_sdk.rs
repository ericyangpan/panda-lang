use super::{Program, check, trace};

#[test]
fn map_queries_preserve_absence_and_both_snapshot_directions() {
    let source = r#"fn label(_ flag: Bool) -> String
  if flag
    "true"
  else
    "false"

type Kind
  Plain
  Special

fn has?[K, V](_ table: Map[K, V], _ key: K)
  forbids HeapAlloc

  table.contains?(key)

fn ids[K, V](_ table: Map[K, V]) -> Array[K]
  forbids HeapAlloc

  table.keys()

fn rows[K, V](_ table: Map[K, V]) -> Array[V]
  forbids HeapAlloc

  table.values()

fn main()
  fails Bounds
  uses Console

  mut flags = Map[String, Option[Int]]()
  do print(label(has?(flags, "🐼")))
  do print(ids(flags).length())
  do print(rows(flags).length())
  flags.set!("🐼", None)
  flags.set!("", Some(12))
  do print(label(has?(flags, "🐼")))
  do print(label(has?(flags, "")))
  do print(label(has?(flags, "missing")))
  let before = rows(flags)
  flags.set!("🐼", Some(4))
  match try before.first().require(Bounds)
    None -> do print("none")
    Some(n) -> do print(n)
  do print(try (try flags.values().first().require(Bounds)).require(Bounds))
  mut groups = Map[Kind, Array[Int]]()
  groups.set!(Special, [8, 7])
  groups.set!(Plain, [4])
  mut keys = ids(groups)
  mut values = rows(groups)
  try keys.set!(0, Plain)
  try values.set!(0, [9])
  do print(label((try keys.get(0).require(Bounds)) == Plain))
  do print(try (try values.get(0).require(Bounds)).first().require(Bounds))
  do print(label(has?(groups, Special)))
  do print(label((try groups.keys().first().require(Bounds)) == Special))
  do print(try (try groups.get(Special).require(Bounds)).first().require(Bounds))
  do print(try (try groups.values().last().require(Bounds)).first().require(Bounds))
"#;
    let expected = "false\n0\n0\ntrue\ntrue\nfalse\nnone\n4\ntrue\n9\ntrue\ntrue\n8\n4\n";
    Program::new(source).verify(b"", expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "query.pnd", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_columns_stay_aligned_across_rehashes_and_replacement() {
    use std::fmt::Write;
    let source = r#"fn label(_ flag: Bool) -> String
  if flag
    "true"
  else
    "false"

fn main()
  fails Bounds, Overflow
  uses Console

  mut table = Map[Int, Int]()
  table.set!(Int.max, 5)
  table.set!(Int.min, 6)
  let initial_keys = table.keys()
  let initial_values = table.values()
  mut step = 0
  while step < 128
    table.set!(try (step * 256), step)
    try step += 1
  table.set!(Int.max, 7)
  table.set!(256, 8)
  for k in initial_keys
    do print(k)
  for v in initial_values
    do print(v)
  let keys = table.keys()
  let values = table.values()
  mut position = 0
  for key in table
    do print(try keys.get(position).require(Bounds))
    do print(try values.get(position).require(Bounds))
    do print(label(table.contains?(key)))
    do print(try table.get(key).require(Bounds))
    try position += 1
  do print(label(table.contains?(-256)))
"#;
    let mut expected = format!("{}\n{}\n5\n6\n", i64::MAX, i64::MIN);
    for (key, value) in [(i64::MAX, 7), (i64::MIN, 6)]
        .into_iter()
        .chain((0..128).map(|i| (i * 256, if i == 1 { 8 } else { i })))
    {
        writeln!(expected, "{key}\n{value}\ntrue\n{value}").unwrap();
    }
    expected.push_str("false\n");
    Program::new(source).verify(b"", &expected, None);
}

#[test]
fn map_column_queries_retain_only_the_requested_column() {
    let source = r#"fn label(_ flag: Bool) -> String
  if flag
    "true"
  else
    "false"

fn main()
  uses Console

  mut table = Map[Int, Int]()
  table.set!(4, 11)
  let keys = table.keys()
  let values = table.values()
  do print(label(table.contains?(4)))
  do print(keys.length())
  do print(values.length())
  do print(table.length())
"#;
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "columns.pnd", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"true\n1\n1\n1\n");
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 3, "{memory}");
        assert_eq!(memory["copiedBytes"], 0, "{memory}");
        assert_eq!(memory["retains"], 2, "{memory}");
        assert_eq!(memory["liveBlocks"], 0);
    }
}

#[test]
fn map_queries_enforce_key_type_labels_arity_and_storage_privacy() {
    for (expr, reason) in [
        ("table.contains?(1)", "expected String"),
        ("table.contains?(key: \"a\")", "positional"),
        ("table.keys(0)", "argument"),
        ("table.values(0)", "argument"),
        ("table.keys", "map storage is private"),
        ("table.values", "map storage is private"),
        ("table.slots", "map storage is private"),
        ("table.probe(\"a\")", "unknown method"),
    ] {
        let source = format!("fn main()\n  let table = Map[String, Int]()\n  discard {expr}\n");
        let issue = check(&source).unwrap_err();
        assert!(issue.message.contains(reason), "{expr}: {issue:?}");
    }
}
