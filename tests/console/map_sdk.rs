use super::{Program, check, trace};

#[test]
fn map_queries_preserve_absence_and_both_snapshot_directions() {
    let source = r#"type Kind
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
  do print(has?(flags, "🐼"))
  do print(ids(flags).length())
  do print(rows(flags).length())
  flags.set!("🐼", None)
  flags.set!("", Some(12))
  do print(has?(flags, "🐼"))
  do print(has?(flags, ""))
  do print(has?(flags, "missing"))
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
  do print((try keys.get(0).require(Bounds)) == Plain)
  do print(try (try values.get(0).require(Bounds)).first().require(Bounds))
  do print(has?(groups, Special))
  do print((try groups.keys().first().require(Bounds)) == Special)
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
fn map_replacement_returns_the_previous_option_and_transfers_unique_storage() {
    let source = r#"fn put[K, V](mut _ table: Map[K, V], _ key: K, _ value: V) -> Option[V]
  table.replace!(key, value)

fn main()
  fails Bounds
  uses Console

  mut table = Map[String, Option[Array[Int]]]()
  match put(mut table, "a", None)
    None -> do print("missing")
    Some(_) -> fail Bounds
  match try put(mut table, "a", Some(Array(3, 7))).require(Bounds)
    None -> do print("stored none")
    Some(_) -> fail Bounds
  mut old = try (try put(mut table, "a", None).require(Bounds)).require(Bounds)
  try old.set!(0, 8)
  do print(try old.first().require(Bounds))
  do print(table.contains?("a"))
  match try table.get("a").require(Bounds)
    None -> do print("none")
    Some(_) -> fail Bounds
"#;
    let expected = "missing\nstored none\n8\ntrue\nnone\n";
    Program::new(source).verify(b"", expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "replace.pnd", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 4);
        assert_eq!(memory["poolHits"], 0);
        assert_eq!(memory["copiedBytes"], 0);
        assert_eq!(memory["liveBlocks"], 0);
        assert_eq!(memory["liveBytes"], 0);
    }
}

#[test]
fn map_columns_stay_aligned_across_rehashes_and_replacement() {
    use std::fmt::Write;
    let source = r#"fn main()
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
    do print(table.contains?(key))
    do print(try table.get(key).require(Bounds))
    try position += 1
  do print(table.contains?(-256))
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
    let source = r#"fn main()
  uses Console

  mut table = Map[Int, Int]()
  table.set!(4, 11)
  let keys = table.keys()
  let values = table.values()
  do print(table.contains?(4))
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
fn map_remove_matches_an_ordered_list_across_collisions_growth_and_reinsertion() {
    use std::fmt::Write;
    let program = Program::new(
        r#"use std.json

fn main()
  fails InputError, json.DecodeError, Bounds
  uses Console

  let edits = try json.decode[Array[Array[Int]]](try do read_stdin())
  mut table = Map[Int, Int]()
  for edit in edits
    let key = try edit.first().require(Bounds)
    let old = match edit.get(1)
      Some(value) -> table.replace!(key, value)
      None -> table.remove!(key)
    match old
      Some(value) -> do print(value)
      None -> do print("missing")
    do print(table.contains?(key))
    do print(table.length())
    for current in table
      do print(current)
      do print(try table.get(current).require(Bounds))
  for key in table
    do print(try table.remove!(key).require(Bounds))
  do print(table.length())
"#,
    );
    // With 16 slots, keys 49, 61 and 66 hash to slot 15. Key 0 hashes to slot 0.
    // Removing 49 must skip 0 in its home slot and move 61 across the wraparound.
    let cluster = [49, 0, 17, 61, 3, 35, 66, 13];
    let mut edits = vec![vec![49]];
    for key in cluster {
        edits.push(vec![key, key + 1]);
    }
    for key in [49, 61, 13, 3, 0, 66, 35, 17].into_iter().cycle().take(24) {
        edits.extend([vec![key], vec![key], vec![key, -key]]);
    }
    for key in (-20..20).chain([i64::MIN, i64::MAX]) {
        edits.push(vec![key, key]);
    }
    for key in [i64::MAX, 0, -19, 18, i64::MIN, 49] {
        edits.extend([vec![key], vec![key, 42]]);
    }

    let mut expected = String::new();
    let mut rows: Vec<(i64, i64)> = vec![];
    for edit in &edits {
        let key = edit[0];
        let value = edit.get(1);
        if let Some(pos) = rows.iter().position(|row| row.0 == key) {
            writeln!(expected, "{}", rows[pos].1).unwrap();
            if let Some(&value) = value {
                rows[pos].1 = value;
            } else {
                rows.remove(pos);
            }
        } else {
            expected.push_str("missing\n");
            if let Some(&value) = value {
                rows.push((key, value));
            }
        }
        writeln!(expected, "{}\n{}", value.is_some(), rows.len()).unwrap();
        for (k, v) in &rows {
            writeln!(expected, "{k}\n{v}").unwrap();
        }
    }
    for (_, value) in rows {
        writeln!(expected, "{value}").unwrap();
    }
    expected.push_str("0\n");
    program.verify(&serde_json::to_vec(&edits).unwrap(), &expected, None);
}

#[test]
fn map_remove_preserves_optional_payloads_snapshots_and_rollback() {
    let source = r#"use std.json

fn rollback[K, V](mut _ table: Map[K, V], _ key: K)
  fails Bounds

  discard try table.remove!(key).require(Bounds)
  discard try table.remove!(key).require(Bounds)

fn main()
  fails InputError, Bounds, json.EncodeError
  uses Console

  let key = try do read_stdin()
  mut table = Map[String, Option[Array[String]]]()
  table.set!("empty", None)
  table.set!(key, Some([key, "β"]))
  table.set!("z", Some(["tail"]))
  let original = table
  let names = table.keys()
  let rows = table.values()
  match rollback(mut table, key)
    Ok(_) -> do print("unexpected")
    Err(_) -> do print(try json.encode(table))
  match try table.remove!("empty").require(Bounds)
    None -> do print("stored none")
    Some(_) -> fail Bounds
  match table.remove!("empty")
    None -> do print("missing")
    Some(_) -> fail Bounds
  mut removed = try (try table.remove!(key).require(Bounds)).require(Bounds)
  try removed.set!(0, "edited")
  table.set!(key, Some(removed))
  do print(try json.encode(original))
  do print(try json.encode(names))
  do print(try json.encode(rows))
  do print(try json.encode(table))
"#;
    let expected = r#"{"empty":null,"🍐":["🍐","β"],"z":["tail"]}
stored none
missing
{"empty":null,"🍐":["🍐","β"],"z":["tail"]}
["empty","🍐","z"]
[null,["🍐","β"],["tail"]]
{"z":["tail"],"🍐":["edited","β"]}
"#;
    let input = "🍐".as_bytes();
    Program::new(source).verify(input, expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "remove.pnd", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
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
        ("table.insert_at!(0, \"a\", 1)", "unknown method"),
        ("table.insert_or_find!(\"a\", 1)", "unknown method"),
        ("table.increment!(\"a\")", "unknown method"),
        ("table.close_gap!(1)", "unknown method"),
        ("table.shift_indices!(1)", "unknown method"),
        ("table.remove!(1)", "expected String"),
        ("table.remove!(key: \"a\")", "positional"),
        ("table.remove!()", "expects 1 argument"),
        ("table.remove!(\"a\", \"b\")", "expects 1 argument"),
        ("try table.remove!(\"a\")", "requires a fallible expression"),
        ("do table.remove!(\"a\")", "pure call"),
    ] {
        let source = format!("fn main()\n  mut table = Map[String, Int]()\n  discard {expr}\n");
        let issue = check(&source).unwrap_err();
        assert!(issue.message.contains(reason), "{expr}: {issue:?}");
    }
    let error = check("fn main()\n  let table = Map[Int, Int]()\n  discard table.remove!(1)\n")
        .unwrap_err();
    assert!(error.message.contains("immutable"), "{error:?}");
}
