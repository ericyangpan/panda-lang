use super::{Program, check, trace};

#[test]
fn map_queries_preserve_absence_and_both_snapshot_directions() {
    let source = r#"type Kind
  Plain
  Special

fn has?[K, V](table: Map[K, V], key: K)
  forbids HeapAlloc

  table.contains?(key)

fn ids[K, V](table: Map[K, V]) -> Array[K]
  forbids HeapAlloc

  table.keys()

fn rows[K, V](table: Map[K, V]) -> Array[V]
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
        let report = trace(source, "query.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_positions_read_aligned_rows_without_losing_nested_options_or_snapshots() {
    let source = r#"fn key[K, V](table: Map[K, V], index: Int) -> Option[K]
  forbids HeapAlloc

  table.key_at(index)

fn value[K, V](table: Map[K, V], index: Int) -> Option[V]
  forbids HeapAlloc

  table.value_at(index)

fn main()
  fails InputError, Bounds
  uses Console

  let name = try do read_stdin()
  mut table = Map[String, Option[Array[String]]]()
  if key(table, 0).some?() or value(table, 0).some?()
    fail Bounds
  table.set!("b", Some(["old"]))
  table.set!(name, None)
  table.set!("a", Some(["tail"]))
  table.set!("b", Some([name]))
  for index in [Int.min, -4294967296, -1, table.length(), 4294967296, Int.max]
    if key(table, index).some?() or value(table, index).some?()
      fail Bounds
  do print(try key(table, 0).require(Bounds))
  mut row = try (try value(table, 0).require(Bounds)).require(Bounds)
  try row.set!(0, "edited")
  let original = try (try table.value_at(0).require(Bounds)).require(Bounds)
  let saved = try key(table, 1).require(Bounds)
  do print((try value(table, 1).require(Bounds)).none?())
  discard table.remove!(name)
  table.set!(name, Some(["new"]))
  for index in [0, 1, 2]
    do print(try key(table, index).require(Bounds))
    let current = try (try value(table, index).require(Bounds)).require(Bounds)
    do print(try current.first().require(Bounds))
  table.clear!()
  do print(key(table, 0).none?() and value(table, 0).none?())
  do print(saved)
  do print(try original.first().require(Bounds))
  do print(try row.first().require(Bounds))
"#;
    let input = "🐼".as_bytes();
    let expected = "b\ntrue\nb\n🐼\na\ntail\n🐼\nnew\ntrue\n🐼\n🐼\nedited\n";
    Program::new(source).verify(input, expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "positions.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_position_reads_never_retain_or_copy_the_columns() {
    let source = r#"fn main()
  fails Bounds
  uses Console

  mut table = Map[Int, Int]()
  table.set!(49, 11)
  table.set!(61, 12)
  do print(try table.key_at(1).require(Bounds))
  do print(try table.value_at(0).require(Bounds))
  do print(table.key_at(-1).none?())
  do print(table.value_at(2).none?())
"#;
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "positions.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"61\n11\ntrue\ntrue\n");
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 3, "{memory}");
        for metric in [
            "poolHits",
            "copiedBytes",
            "retains",
            "liveBlocks",
            "liveBytes",
        ] {
            assert_eq!(memory[metric], 0, "{memory}");
        }
    }
}

#[test]
fn map_replacement_returns_the_previous_option_and_transfers_unique_storage() {
    let source = r#"fn put[K, V](mut table: Map[K, V], key: K, value: V) -> Option[V]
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
        let report = trace(source, "replace.panda", last_use)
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
    do print(try table.key_at(position).require(Bounds))
    do print(try table.value_at(position).require(Bounds))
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
        writeln!(expected, "{key}\n{value}\n{key}\n{value}\ntrue\n{value}").unwrap();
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
        let report = trace(source, "columns.panda", last_use)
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

fn rollback[K, V](mut table: Map[K, V], key: K)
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
        let report = trace(source, "remove.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_clear_preserves_active_iteration_nested_snapshots_and_rollback() {
    let source = r#"use std.json

type Catalog
  mut rows: Map[String, Option[Array[String]]]

fn cancel[K, V](mut table: Map[K, V], key: K, value: V)
  fails Bounds

  table.clear!()
  table.set!(key, value)
  fail Bounds

fn main()
  fails InputError, Bounds, json.EncodeError
  uses Console

  let key = try do read_stdin()
  mut catalog = Catalog(rows: Map[String, Option[Array[String]]]())
  catalog.rows.clear!()
  catalog.rows.set!("empty", None)
  catalog.rows.set!(key, Some([key, "β"]))
  catalog.rows.set!("last", Some(["tail"]))
  match cancel(mut catalog.rows, key, None)
    Ok(_) -> fail Bounds
    Err(_) -> do print(try json.encode(catalog.rows))
  let original = catalog.rows
  let names = catalog.rows.keys()
  let values = catalog.rows.values()
  for name in catalog.rows
    catalog.rows.clear!()
    do print(name)
    do print(catalog.rows.contains?(name))
  do print(try json.encode(catalog.rows))
  do print(catalog.rows.values().length())
  catalog.rows.set!("last", None)
  catalog.rows.set!(key, Some(["new"]))
  catalog.rows.set!("empty", Some([key]))
  do print(try json.encode(catalog.rows))
  do print(original.contains?(key))
  do print(try json.encode(original))
  do print(try json.encode(names))
  do print(try json.encode(values))
  catalog.rows.clear!()
  do print(catalog.rows.length())
"#;
    let expected = r#"{"empty":null,"🍐":["🍐","β"],"last":["tail"]}
empty
false
🍐
false
last
false
{}
0
{"last":null,"🍐":["new"],"empty":["🍐"]}
true
{"empty":null,"🍐":["🍐","β"],"last":["tail"]}
["empty","🍐","last"]
[null,["🍐","β"],["tail"]]
0
"#;
    let input = "🍐".as_bytes();
    Program::new(source).verify(input, expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "clear.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_updates_match_ordered_batches_across_collisions_and_growth() {
    use std::fmt::Write;
    let program = Program::new(
        r#"use std.json

fn main()
  fails InputError, Bounds, json.DecodeError, Overflow
  uses Console

  let batches = try json.decode[Array[Array[Int]]](try do read_stdin())
  mut table = Map[Int, Int]()
  for batch in batches
    mut incoming = Map[Int, Int]()
    mut position = 0
    for key in batch
      do print(incoming.get_or_insert!(key, position))
      try position += 1
    table.merge!(incoming)
    do print(table.length())
    for key in table
      do print(key)
      do print(try table.get(key).require(Bounds))
"#,
    );
    // 49, 61 and 66 share home slot 15 before the first growth.
    let batches = vec![
        vec![],
        vec![49, 0, 61, 49, 17, 66],
        vec![61, 35, 66, 0, 3, 35, 49, 13],
        (0..180).map(|i| i * 19 % 73).collect(),
        vec![i64::MAX, 49, i64::MIN, i64::MAX, -2, 0],
        vec![],
    ];
    let mut expected = String::new();
    let mut table: Vec<(i64, usize)> = vec![];
    for batch in &batches {
        for &key in batch {
            let first = batch.iter().position(|&k| k == key).unwrap();
            writeln!(expected, "{first}").unwrap();
            if let Some(row) = table.iter_mut().find(|entry| entry.0 == key) {
                row.1 = first;
            } else {
                table.push((key, first));
            }
        }
        writeln!(expected, "{}", table.len()).unwrap();
        for (key, value) in &table {
            writeln!(expected, "{key}\n{value}").unwrap();
        }
    }
    program.verify(&serde_json::to_vec(&batches).unwrap(), &expected, None);
}

#[test]
fn map_updates_evaluate_defaults_preserve_nested_snapshots_and_roll_back() {
    let source = r#"use std.json

fn fallback(mut log: Array[Int]) -> Option[Array[String]]
  log.append!(1)
  Some(["default"])

fn rollback[K, V](mut table: Map[K, V], other: Map[K, V], key: K, value: V)
  fails Bounds

  table.merge!(other)
  discard table.get_or_insert!(key, value)
  fail Bounds

fn main()
  fails InputError, Bounds, json.EncodeError
  uses Console

  let key = try do read_stdin()
  mut table = Map[String, Option[Array[String]]]()
  table.set!("empty", None)
  table.set!("keep", Some(["old"]))
  mut log: Array[Int] = []
  match table.get_or_insert!("empty", fallback(mut log))
    None -> do print("stored none")
    Some(_) -> fail Bounds
  mut first = try table.get_or_insert!(key, fallback(mut log)).require(Bounds)
  try first.set!(0, "outside")
  do print(log.length())
  mut other = Map[String, Option[Array[String]]]()
  other.set!("z", Some(["tail"]))
  other.set!("keep", Some([key]))
  other.set!("x", None)
  let saved = table
  match rollback(mut table, other, "extra", None)
    Ok(_) -> fail Bounds
    Err(_) -> do print(try json.encode(table))
  table.merge!(other)
  mut changed = try table.get_or_insert!("keep", None).require(Bounds)
  try changed.set!(0, "edited")
  table.set!("keep", Some(changed))
  table.merge!(table)
  do print(try json.encode(saved))
  do print(try json.encode(other))
  do print(try json.encode(table))
"#;
    let expected = r#"stored none
2
{"empty":null,"keep":["old"],"🐼":["default"]}
{"empty":null,"keep":["old"],"🐼":["default"]}
{"z":["tail"],"keep":["🐼"],"x":null}
{"empty":null,"keep":["edited"],"🐼":["default"],"z":["tail"],"x":null}
"#;
    let input = "🐼".as_bytes();
    Program::new(source).verify(input, expected, None);
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "updates.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn map_hits_and_empty_merges_never_detach_shared_columns() {
    let source = r#"fn main()
  uses Console

  mut table = Map[Int, Int]()
  mut other = Map[Int, Int]()
  table.merge!(other)
  other.set!(49, 1)
  other.set!(61, 2)
  table.merge!(other)
  do print(table.get_or_insert!(61, 9))
  table.merge!(table)
  do print(table.get_or_insert!(49, 3))
  do print(other.length())
  do print(table.length())
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "merge.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"2\n1\n2\n2\n");
        assert_eq!(report["memory"]["liveBlocks"], 0);
        let sites = report["sites"].as_array().unwrap();
        let updates = sites
            .iter()
            .filter(|s| s["operation"] == "merge!" || s["operation"] == "get_or_insert!")
            .collect::<Vec<_>>();
        assert_eq!(updates.len(), 5);
        for site in updates {
            let blocks = site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap();
            if site["location"]["startByte"] == source.find("table.merge!(table)").unwrap() {
                // A self-merge can detach the values, never the keys or hash index.
                assert!(blocks <= 1);
                assert!(site["copiedBytes"].as_u64().unwrap() <= 16);
            } else {
                assert_eq!(blocks, 0);
                assert_eq!(site["copiedBytes"], 0);
                assert_eq!(site["inPlaceWrites"], 0);
            }
        }
    }
}

#[test]
fn map_queries_enforce_key_type_labels_arity_and_storage_privacy() {
    for (expr, reason) in [
        ("table.contains?(1)", "expected String"),
        ("table.contains?(other_key: \"a\")", "argument label"),
        ("table.key_at(\"a\")", "expected Int"),
        ("table.value_at(false)", "expected Int"),
        ("table.key_at(other_index: 0)", "argument label"),
        ("table.value_at(other_index: 0)", "argument label"),
        ("table.key_at()", "expects 1 argument"),
        ("table.value_at(1, 2)", "expects 1 argument"),
        ("try table.key_at(1)", "requires a fallible expression"),
        ("do table.value_at(0)", "pure call"),
        ("[1].key_at(0)", "unknown method"),
        ("[1].value_at(0)", "unknown method"),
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
        ("table.get_or_insert!(1, 2)", "expected String"),
        ("table.get_or_insert!(\"a\", \"b\")", "expected Int"),
        (
            "table.get_or_insert!(other_key: \"a\", 1)",
            "argument label",
        ),
        ("table.get_or_insert!(\"a\")", "expects 2 argument"),
        (
            "try table.get_or_insert!(\"a\", 1)",
            "requires a fallible expression",
        ),
        ("table.merge!(Map[Int, Int]())", "expected Map[String, Int]"),
        (
            "table.merge!(Map[String, Bool]())",
            "expected Map[String, Int]",
        ),
        ("table.merge!(unexpected: table)", "argument label"),
        ("table.merge!()", "expects 1 argument"),
        ("table.remove!(1)", "expected String"),
        ("table.remove!(other_key: \"a\")", "argument label"),
        ("table.remove!()", "expects 1 argument"),
        ("table.remove!(\"a\", \"b\")", "expects 1 argument"),
        ("try table.remove!(\"a\")", "requires a fallible expression"),
        ("do table.remove!(\"a\")", "pure call"),
        ("table.clear!(0)", "expects 0 argument"),
        (
            "table.clear![String, Int]()",
            "infer their types from the receiver",
        ),
        ("Map[String, Int]().clear!()", "writable binding or field"),
        ("try table.clear!()", "requires a fallible expression"),
        ("do table.clear!()", "pure call"),
    ] {
        let source = format!("fn main()\n  mut table = Map[String, Int]()\n  discard {expr}\n");
        let issue = check(&source).unwrap_err();
        assert!(issue.message.contains(reason), "{expr}: {issue:?}");
    }
    for method in ["key_at", "value_at"] {
        let source = format!(
            "fn read(table: Map[String, Int])\n  forbids HeapAlloc\n\n  discard table.{method}(Array(1, 0).length())"
        );
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, panda_lang::Code::ALLOCATION, "{error:?}");
        assert_eq!(&source[error.span.start..error.span.end], "Array");
    }
    for call in [
        "remove!(1)",
        "get_or_insert!(1, 2)",
        "merge!(table)",
        "clear!()",
    ] {
        let source = format!("fn main()\n  let table = Map[Int, Int]()\n  discard table.{call}\n");
        let error = check(&source).unwrap_err();
        assert!(error.message.contains("immutable"), "{error:?}");
    }
}

#[test]
fn explicit_map_method_type_arguments_never_suggest_the_sdk_arity() {
    for member in ["key_at", "value_at", "get"] {
        for (count, types) in [(1, "Int"), (2, "Int, Bool"), (3, "Int, Bool, String")] {
            let source =
                format!("fn read(rows: Map[Int, Bool])\n  discard rows.{member}[{types}](0)");
            let issue = check(&source).unwrap_err();
            assert_eq!(issue.code, panda_lang::Code::ARITY);
            assert!(
                issue
                    .message
                    .contains("infer their types from the receiver")
            );
            let report = issue.json("map.panda");
            assert_eq!(report["expected"], 0);
            assert_eq!(report["actual"], count);
        }
    }
}
