use panda_lang::{check, compile_configured, execute_profiled};
use std::collections::BTreeMap;

fn measured(source: &str, expected: &str) -> BTreeMap<String, u64> {
    measure_with(source, expected, true)
}

fn measure_with(source: &str, expected: &str, last_use: bool) -> BTreeMap<String, u64> {
    let wasm = compile_configured(source, true, last_use)
        .unwrap_or_else(|err| panic!("{}", err.render("memory.panda", source)));
    let mut out = vec![];
    let metrics = execute_profiled(&wasm, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    let mut traced = vec![];
    let trace = panda_lang::trace(source, "memory.panda", last_use)
        .unwrap()
        .execute(&mut traced)
        .unwrap();
    assert_eq!(traced, expected.as_bytes());
    assert_eq!(trace["memory"], serde_json::json!(metrics));
    check_sites(source, &trace);
    assert_eq!(metrics["liveBlocks"], 0, "{metrics:?}");
    assert_eq!(metrics["liveBytes"], 0, "{metrics:?}");
    assert!(metrics["heapBytes"] >= metrics["peakLiveBytes"] + 16 * metrics["allocations"]);
    assert_eq!(
        metrics["releases"],
        metrics["allocations"] + metrics["poolHits"] + metrics["retains"],
        "{metrics:?}"
    );
    metrics
}

#[test]
fn sparse_write_detaches_shared_storage_only_once() {
    let metrics = measured(
        "fn main()
  uses Console

  mut data = Array(4, 0)
  let saved = data
  match data.set!(2, 10)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  match data.set!(3, 20)
    Ok(_) -> ()
    Err(_) -> do print(-2)
  for value in saved
    do print(value)
  for value in data
    do print(value)",
        "0\n0\n0\n0\n0\n0\n10\n20\n",
    );
    assert_eq!(metrics["allocations"], 2);
    assert_eq!(metrics["copiedBytes"], 32);
    assert_eq!(metrics["peakLiveBytes"], 64);
    assert_eq!(metrics["inPlaceWrites"], 1);
}

#[test]
fn full_overwrite_preserves_snapshots_without_copying_old_elements() {
    let metrics = measured(
        "fn main()
  uses Console

  mut data = Array(2, 7)
  let saved = data
  data.fill!(3)
  for item in saved
    do print(item)
  for item in data
    do print(item)",
        "7\n7\n3\n3\n",
    );
    assert_eq!(metrics["allocations"], 2);
    assert_eq!(metrics["copiedBytes"], 0);
}

#[test]
fn checked_read_and_write_never_truncate_an_index_or_modify_on_failure() {
    for index in ["-1", "2", "4294967296", "Int.min", "Int.max"] {
        let program = format!(
            "fn main()
  uses Console

  mut data = Array(2, 5)
  let saved = data
  match data.set!({index}, 9)
    Ok(_) -> do print(-1)
    Err(reason) ->
      match reason
        Bounds -> do print(1)
  match data.get({index})
    Some(n) -> do print(n)
    None -> do print(2)
  for x in data
    do print(x)
  do print(saved.length())"
        );
        let metrics = measured(&program, "1\n2\n5\n5\n2\n");
        assert_eq!(metrics["allocations"], 1);
        assert_eq!(metrics["copiedBytes"], 0);
    }
    measured(
        "fn main()\n  uses Console\n\n  let empty = Array(0, 0)\n  do print(empty.length())\n  match empty.get(0)\n    Some(n) -> do print(n)\n    None -> do print(-1)",
        "0\n-1\n",
    );
    for source in [
        "fn main()\n  Array(-1, 0)",
        "fn main()\n  let n = 5\n  Array(n, 0)",
        "fn main()\n  Array(16777217, 0)",
        "fn main()\n  let a = []\n  a.fill!(2)",
    ] {
        assert!(check(source).is_err(), "{source}");
    }
}

#[test]
fn a_checked_helper_does_not_introduce_a_snapshot() {
    let source = "type Samples
  mut data: Array[Int]

fn put(mut _ items: Array[Int], _ i: Int)
  fails Bounds
  try items.set!(i, i)

extend Samples
  fn update!(_ i: Int)
    fails Bounds
    try put(mut @data, i)

fn main()
  fails Bounds, Overflow
  uses Console
  mut samples = Samples(data: Array(16384, -1))
  mut i = 0
  while i < 8
    try samples.update!(i)
    try i += 1
  do print(try samples.data.get(7).require(Bounds))";
    let saved = source.replace("  mut i =", "  let original = samples\n  mut i =")
        + "\n  do print(try original.data.get(0).require(Bounds))";
    for last_use in [false, true] {
        let m = measure_with(source, "7\n", last_use);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 8);
        let m = measure_with(&saved, "7\n-1\n", last_use);
        assert_eq!(m["copiedBytes"], 131072);
        assert_eq!(m["inPlaceWrites"], 7);
    }
}

#[test]
fn only_rejected_updates_and_real_observers_need_snapshots() {
    let source = include_str!("fixtures/guarded_mutation.panda");
    for last_use in [false, true] {
        let m = measure_with(
            source,
            "ok\nbounds\nlimit\n7\nbounds\nok\n7\n10\n42\n",
            last_use,
        );
        // One detached write on rejection and one with an explicit snapshot.
        // The first successful call and both failed writes need no copy.
        assert_eq!(m["copiedBytes"], 2 * 4 * 8);
        assert_eq!(m["inPlaceWrites"], 1);
    }
}

#[test]
fn a_rejected_store_executes_the_checks_but_never_detaches_the_map() {
    let source = include_str!("fixtures/deferred_store.panda");
    let expected = "negative\n-2\nlimit\n0\nok\nlimit\n1\noverflow\n1\n1\n1\n";
    for last_use in [true, false] {
        let m = measure_with(source, expected, last_use);
        assert_eq!(m["copiedBytes"], 0);
    }
    // Six attempts, including two simultaneous errors and a rejected insert.
    let report = panda_lang::trace(source, "memory.panda", true)
        .unwrap()
        .execute(&mut vec![])
        .unwrap();
    let start = source.find("counts.set!").unwrap();
    let site = report["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["location"]["startByte"] == start)
        .unwrap();
    assert_eq!(site["executions"], 1);
}

#[test]
fn guard_order_does_not_change_map_growth_or_rejection_cost() {
    let source = "fn put(mut _ table: Map[Int, Int], _ key: Int, _ value: Int)
  fails Bounds
  if value < 0
    fail Bounds
  table.set!(key, value)

fn change(mut _ table: Map[Int, Int], _ key: Int, _ value: Int)
  fails Bounds
  UPDATE

fn main()
  fails Bounds, Overflow
  uses Console
  mut table = Map[Int, Int]()
  mut i = 0
  while i < 512
    try change(mut table, i, i)
    try i += 1
  match change(mut table, 0, i)
    Ok(_) -> do print(-1)
    Err(_) -> do print(table.length())
  do print(table.get(0).value_or(-1))
  do print(table.get(511).value_or(-1))";
    let reject = "if value >= 512\n    fail Bounds";
    let call = "try put(mut table, key, value)";
    let store = "table.set!(key, value)";
    for last_use in [true, false] {
        let run = |a: &str, b: &str| {
            let body = source.replace("UPDATE", &format!("{a}\n  {b}"));
            measure_with(&body, "512\n0\n511\n", last_use)
        };
        let baseline = run(reject, call);
        // The two dense columns grow from 8 rows to 512. Rejection adds
        // no copying, including when automatic transfers are disabled.
        assert_eq!(baseline["copiedBytes"], (512 - 8) * 2 * 8);
        for write in [call, store] {
            let m = run(write, reject);
            for key in [
                "copiedBytes",
                "peakLiveBytes",
                "allocations",
                "inPlaceWrites",
            ] {
                assert_eq!(m[key], baseline[key], "{write}, {key}");
            }
        }
    }
}

#[test]
fn a_deferred_fill_cannot_skip_a_fallible_value() {
    let source = "fn set(mut _ rows: Array[Int], _ n: Int)
  fails Overflow
  rows.fill!(try (n + 1))

fn change(mut _ rows: Array[Int], _ n: Int, _ reject: Bool)
  fails Bounds, Overflow
  try set(mut rows, n)
  if reject
    fail Bounds

fn main()
  uses Console
  mut rows = Array(3, 0)
  match change(mut rows, Int.max, true)
    Ok(_) -> do print(-1)
    Err(Bounds) -> do print(1)
    Err(Overflow) -> do print(2)
  do print(rows.get(0).value_or(-1))";
    for last in [false, true] {
        measure_with(source, "2\n0\n", last);
    }
}

#[test]
fn a_propagating_batch_can_reuse_only_an_unobserved_local() {
    let source = "fn batch(mut _ items: Array[Int], _ index: Int)
  fails Bounds
  try items.set!(0, 7)
  try items.set!(index, 8)

fn main()
  fails Bounds
  uses Console
  mut rows = Array(16384, -1)
  try batch(mut rows, 1)
  do print(try rows.get(1).require(Bounds))";
    let saved = source.replace("  try batch(", "  let old = rows\n  try batch(")
        + "\n  do print(try old.get(0).require(Bounds))";
    for last_use in [false, true] {
        let m = measure_with(source, "8\n", last_use);
        assert_eq!(m["copiedBytes"], if last_use { 0 } else { 131072 });
        let m = measure_with(&saved, "8\n-1\n", last_use);
        assert_eq!(m["copiedBytes"], 131072);
        measure_with(
            include_str!("fixtures/transfer_on_success.panda"),
            "7\n0\n1\n8\n7\n1\n8\n10\n11\n10\n12\n",
            last_use,
        );
    }
}

#[test]
fn ordinary_arguments_have_independent_rollback_and_loan_plans() {
    let source = include_str!("fixtures/direct_mutation.panda");
    for last_use in [true, false] {
        let m = measure_with(source, "1\n2\n7\n8\n2\n9\n", last_use);
        // Two rollback snapshots for the first parameter of change, and
        // one real alias passed to use_old. Each contains two Int values.
        assert_eq!(m["copiedBytes"], 3 * 16);
        assert_eq!(m["inPlaceWrites"], 2);
    }
}

#[test]
fn failed_mutations_discard_the_callees_copy() {
    measured(
        "fn update(mut _ data: Array[Int])
  fails Bounds
  try data.set!(0, 100)
  try data.set!(3, 200)
fn main()
  uses Console

  mut data = Array(3, 4)
  match update(mut data)
    Ok(_) -> do print(-1)
    Err(_) -> do print(0)
  for item in data
    do print(item)",
        "0\n4\n4\n4\n",
    );
}

#[test]
fn pending_call_operands_loop_cursors_and_temporary_fields_release_on_failure() {
    let source = "type Bundle
  left: Array[Int]
  n: Int
  right: Array[Int]

fn bundle() -> Bundle
  Bundle(left: Array(4, 6), n: 8, right: Array(2, 3))

fn choose(_ b: Bundle, _ index: Int) -> Int
  b.n

fn read() -> Int
  fails Overflow
  for n in bundle().left
    if n > 0
      discard choose(bundle(), try (Int.max + 1))
      break
  0

fn main()
  uses Console

  match read()
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)

  do print(bundle().n)
  do print(bundle().right.length())";
    measured(source, "-1\n8\n2\n");
}

#[test]
fn alias_inside_record_and_stored_result_are_independent() {
    measured(
        "type Pair
  mut first: Array[Int]
  second: Array[Int]
fn copy(_ data: Pair) -> Pair
  fails Overflow
  data
fn main()
  uses Console

  let original = Pair(first: Array(2, 5), second: Array(1, 8))
  let saved = copy(original)
  mut next = original
  next.first.fill!(1)
  match saved
    Ok(p) ->
      for n in p.first
        do print(n)
    Err(_) -> do print(-1)
  for n in next.first
    do print(n)
  for n in original.second
    do print(n)",
        "5\n5\n1\n1\n8\n",
    );
}

#[test]
fn iteration_retains_the_input_and_prior_iterations_reuse_storage() {
    let metrics = measured(
        "fn main()
  uses Console

  mut a = Array(4, 8)
  for n in a
    do print(n)
    a.fill!(2)
    let scratch = Array(10000, n)
    do print(scratch.length())
  for n in a
    do print(n)
    break",
        "8\n10000\n8\n10000\n8\n10000\n8\n10000\n2\n",
    );
    assert!(metrics["poolHits"] >= 2, "{metrics:?}");
    assert_eq!(metrics["copiedBytes"], 0);
}

#[test]
fn a_failed_index_expression_releases_the_temporary_collection() {
    measured(
        "fn read() -> Int
  fails Overflow, Bounds
  try Array(8, 3).get(try (Int.max + 1)).require(Bounds)
fn main()
  uses Console

  match read()
    Ok(n) -> do print(n)
    Err(_) -> do print(9)",
        "9\n",
    );
}

#[test]
fn last_use_transfers_exclusive_storage_but_keeps_needed_snapshots() {
    let source = "fn main()
  uses Console

  let input = Array(16384, 0)
  mut next = input
  match next.set!(16383, 42)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  match next.get(16383)
    Some(n) -> do print(n)
    None -> do print(-2)";
    let optimized = measured(source, "42\n");
    let baseline = measure_with(source, "42\n", false);
    assert_eq!(optimized["allocations"], 1);
    assert_eq!(optimized["copiedBytes"], 0);
    assert_eq!(optimized["retains"], 0);
    assert_eq!(baseline["copiedBytes"], 131072);
    assert_eq!(baseline["peakLiveBytes"], 2 * optimized["peakLiveBytes"]);
    let shared = format!(
        "{source}\n  match input.get(16383)\n    Some(n) -> do print(n)\n    None -> do print(-1)"
    );
    for enabled in [true, false] {
        assert_eq!(
            measure_with(&shared, "42\n0\n", enabled)["copiedBytes"],
            131072
        );
    }
}

#[test]
fn last_use_preserves_loop_inputs_and_mutable_destinations() {
    let source = "fn edit(mut _ data: Array[Int])
  fails Bounds
  try data.set!(0, try data.get(1).require(Bounds))
fn main()
  uses Console

  mut data = Array(3, 9)
  for i in [1,2]
    let copy = data
    do print(copy.length())
  match edit(mut data)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  for n in data
    do print(n)";
    for enabled in [true, false] {
        measure_with(source, "3\n3\n9\n9\n9\n", enabled);
    }
}

#[test]
fn last_use_preserves_a_reference_on_each_branch() {
    let source = "fn select(_ flag: Bool, _ data: Array[Int]) -> Array[Int]
  if flag
    data
  else
    data
fn main()
  uses Console

  let original = Array(2, 9)
  for n in select(false, original)
    do print(n)
  for n in select(true, original)
    do print(n)";
    let metrics = measured(source, "9\n9\n9\n9\n");
    assert_eq!(metrics["retains"], 1);
    assert_eq!(metrics["copiedBytes"], 0);
}

#[test]
fn owned_buffers_transfer_return_freeze_and_borrow_without_copying() {
    let source = "fn edit(take _ input: Buffer[Int]) -> Buffer[Int]
  mut data = take input
  data.fill!(3)
  take data
fn inspect(_ data: Buffer[Int]) -> Int
  data.length()
fn change(mut _ data: Buffer[Int])
  fails Bounds
  try data.set!(1, 5)
fn main()
  uses Console

  let data = Buffer(2, 0)
  mut next = edit(take data)
  do print(inspect(next))
  match change(mut next)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  for n in next
    do print(n)
  let frozen = Array(take next)
  for n in frozen
    do print(n)";
    let m = measured(source, "2\n3\n5\n3\n5\n");
    assert_eq!(m["copiedBytes"], 0);
    assert_eq!(m["allocations"], 1);
    assert_eq!(m["retains"], 0);
}

#[test]
fn thaw_detaches_a_shared_array_and_preserves_all_observers() {
    let source = "fn main()
  uses Console

  let saved = Array(2, 7)
  mut buf = Buffer(saved)
  buf.fill!(1)
  for n in buf
    do print(n)
  for n in saved
    do print(n)";
    let m = measured(source, "1\n1\n7\n7\n");
    assert_eq!(m["copiedBytes"], 16);
    let unique = measured(
        "fn main()\n  uses Console\n\n  let a = Array(2, 7)\n  let b = Buffer(a)\n  do print(b.length())",
        "2\n",
    );
    assert_eq!(unique["copiedBytes"], 0);
}

#[test]
fn consumed_buffer_is_destroyed_on_a_failed_call_even_in_a_loop() {
    let m = measured(
        "fn consume(take _ data: Buffer[Int])
  fails Overflow
  fail Overflow
fn main()
  uses Console

  for n in [1,2,3]
    let own = Buffer(1000, n)
    match consume(take own)
      Ok(_) -> do print(-1)
      Err(_) -> do print(n)",
        "1\n2\n3\n",
    );
    assert_eq!(m["allocations"], 1);
    assert_eq!(m["poolHits"], 2);
}

#[test]
fn views_allocate_and_copy_no_elements_and_keep_the_owner_live() {
    let src = "fn visit(_ part: View[Int])
  uses Console
  do print(part.length())
fn main()
  uses Console

  mut source = Array(16384, 4)
  let window = source.view()
  do print(source.length())
  do visit(window)
  match window.view(100..103)
    Ok(three) ->
      for n in three
        do print(n)
    Err(_) -> do print(-1)
  source.fill!(9)";
    for input in ["Buffer", "Array"] {
        let m = measured(&src.replace("Array", input), "16384\n16384\n4\n4\n4\n");
        assert_eq!(m["allocations"], 1);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["peakLiveBytes"], 131072);
    }
}

#[test]
fn an_expired_view_does_not_prevent_last_use_transfer() {
    let source = "fn main()
  uses Console

  let source = Array(4, 1)
  let v = source.view()
  do print(v.length())
  mut moved = source
  match moved.set!(0, 3)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  for n in moved
    do print(n)";
    let m = measured(source, "4\n3\n1\n1\n1\n");
    assert_eq!(m["retains"], 0);
    assert_eq!(m["copiedBytes"], 0);
}

#[test]
fn a_view_keeps_its_source_alive_during_later_arguments_and_iterations() {
    let source = "fn check(_ v: View[Int], _ other: Array[Int])
  uses Console
  mut tmp = other
  tmp.fill!(7)
  for n in v
    do print(n)
fn main()
  uses Console

  let source = Array(3, 1)
  do check(source.view(), source)
  let data = Array(3, 6)
  for n in data.view()
    mut edited = data
    edited.fill!(0)
    do print(n)";
    for last in [true, false] {
        measure_with(source, "1\n1\n1\n6\n6\n6\n", last);
    }
}

fn check_sites(source: &str, trace: &serde_json::Value) {
    let sites = trace["sites"].as_array().unwrap();
    for key in [
        "allocations",
        "poolHits",
        "inPlaceWrites",
        "copiedBytes",
        "heapBytes",
    ] {
        assert_eq!(
            sites.iter().map(|s| s[key].as_u64().unwrap()).sum::<u64>(),
            trace["memory"][key],
            "{key} in {trace}"
        );
    }
    for site in sites {
        let location = &site["location"];
        let text = &source[location["startByte"].as_u64().unwrap() as usize
            ..location["endByte"].as_u64().unwrap() as usize];
        match site["operation"].as_str().unwrap() {
            "json" => assert!(
                matches!(text, "json" | "derive") || text.ends_with(".path"),
                "{text}"
            ),
            "new" | "array" | "push!" | "set!" | "replace!" if text == "json" => (), // generated collection codec
            "new" => assert!(matches!(text, "Array" | "Buffer" | "Map")),
            "thaw" => assert_eq!(text, "Buffer"),
            "array" => assert!(matches!(text, "[" | "Array" | "Map")),
            "segment" => assert!(matches!(text, "text.scalars" | "text.graphemes"), "{text}"),
            op => assert!(text.ends_with(op), "{text} {op}"),
        }
        assert_eq!(location["file"], "memory.panda");
    }
}

#[test]
fn storage_sites_charge_nested_evaluation_once_and_skip_unreached_operations() {
    let source = "fn build(_ n: Int) -> Array[Int]
  fails Overflow
  Array(3, try (n + 1))
fn read() -> Int
  let data = Buffer(5, 7)
  data.length()
fn main()
  uses Console

  mut a = Array(3, read())
  let old = a
  a.fill!(read())
  match build(Int.max)
    Ok(_) -> do print(0)
    Err(_) -> do print(old.length())
  if false
    let skipped = Buffer(7, 2)
    do print(skipped.length())";
    let trace = panda_lang::trace(source, "memory.panda", true)
        .unwrap()
        .execute(Vec::new())
        .unwrap();
    check_sites(source, &trace);
    let sites = trace["sites"].as_array().unwrap();
    assert_eq!(sites.len(), 5);
    assert_eq!(sites[0]["executions"], 0);
    assert_eq!(sites[1]["executions"], 2);
    assert_eq!(sites[1]["poolHits"], 1);
    assert_eq!(sites[2]["allocations"], 1);
    assert_eq!(sites[3]["operation"], "fill!");
    assert_eq!(sites[3]["allocations"], 1);
    assert_eq!(sites[3]["poolHits"], 0);
    assert_eq!(sites[4]["executions"], 0);
    assert_eq!(trace["memory"]["liveBlocks"], 0);
}

#[test]
fn pipeline_releases_hidden_inputs_including_a_later_failure() {
    measured(
        "fn choose(_ n: Int, data: Array[Int]) -> Int => data.length()
fn run()
  fails Overflow
  for item in [1, 2, 3]
    discard Array(10, item) |> $.length()
  discard Array(12, 0) |> choose(try (Int.max + 1), data: $)
fn main()
  uses Console
  match run()
    Ok(_) -> do print(-1)
    Err(_) -> do print(1)",
        "1\n",
    );
}

#[test]
fn closure_captures_keep_snapshots_alive_and_leave_unrelated_loans_untouched() {
    let source = "fn main()
  uses Console
  mut samples = Array(4, 8)
  let unrelated = Buffer(1, 5)
  let original = fn() => samples
  samples.fill!(1)
  let old = original()
  for n in old
    do print(n)
  do print(original().length())
  do print(unrelated.length())";
    let sparse = source.replace(
        "samples.fill!(1)",
        "match samples.set!(0, 1)\n    Ok(_) -> ()\n    Err(_) -> do print(-1)",
    );
    for last_use in [false, true] {
        for (program, copied) in [(source, 0), (sparse.as_str(), 32)] {
            let metrics = measure_with(program, "8\n8\n8\n8\n4\n1\n", last_use);
            assert_eq!(metrics["copiedBytes"], copied);
        }
    }
}

#[test]
fn growth_moves_initialized_rows_and_detaches_snapshots_in_one_pass() {
    let source = "fn main()
  fails Bounds, Overflow
  uses Console

  mut outer: Array[Array[Int]] = []
  mut i = 0
  while i < 256
    outer.append!(Array(1, i))
    try i += 1
  let snapshot = outer
  outer.append!(Array(1, 256))
  do print((try snapshot.last().require(Bounds)).length())
  do print(outer.length())";
    for enabled in [false, true] {
        let m = measure_with(source, "1\n257\n", enabled);
        // 4 + 8 + ... + 256 outer handles. The last append must grow
        // and detach together. None of the inner arrays is copied.
        assert_eq!(m["copiedBytes"], (512 - 4) * 8);
    }
    let m = measured(include_str!("../examples/0.11/exchange.panda"), "1\n2\n3\n");
    assert_eq!(m["copiedBytes"], 0);
    measured(
        include_str!("fixtures/array_growth.panda"),
        "999\n1000\n1001\nabc\nabc\nabc\nabc\nright\nright\n3\n3\n5\n5\n5\n",
    );
}

#[test]
fn bulk_append_and_reversal_copy_only_observed_prefixes() {
    for enabled in [true, false] {
        let m = measure_with(
            include_str!("fixtures/bulk_arrays.panda"),
            "🛶\n3\n4096\n8192\n2\n7\n11\n514\n0\n",
            enabled,
        );
        // A live snapshot of 4096 two-word rows and one of two integers.
        assert_eq!(m["copiedBytes"], (4096 * 2 + 2) * 8);
    }
}

#[test]
fn empty_singleton_same_position_and_invalid_reorders_never_detach() {
    let source = "fn main()
  fails Bounds
  uses Console

  mut empty = Array[Int](capacity: 8)
  let old_empty = empty
  empty.reverse!()
  empty.rotate!(Int.min)
  match empty.swap!(0, 0)
    Ok(_) -> do print(-1)
    Err(_) -> ()
  mut one = Array(1, 7)
  let saved = one
  one.reverse!()
  one.rotate!(Int.max)
  try one.swap!(0, 0)
  for bad in [Int.min, -1, 1, Int.max]
    match one.swap!(bad, bad)
      Ok(_) -> do print(-2)
      Err(_) -> ()
    match one.swap!(bad, 0)
      Ok(_) -> do print(-3)
      Err(_) -> ()
    match one.swap!(0, bad)
      Ok(_) -> do print(-4)
      Err(_) -> ()
  do print(old_empty.length())
  do print(try saved.first().require(Bounds))
  do print(try one.first().require(Bounds))";
    for last_use in [false, true] {
        let m = measure_with(source, "0\n7\n7\n", last_use);
        assert_eq!(m["allocations"], 2);
        assert_eq!(m["poolHits"], 0);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 0);
    }
}

#[test]
fn reorder_detaches_once_and_skips_the_odd_middle_row() {
    for (retain, observe, copies) in [
        ("", "", 0),
        ("let saved = rows", "discard saved.length()", 1),
    ] {
        let source = format!(
            "fn main()
  uses Console

  mut rows = Array(4097, 1)
  {retain}
  rows.reverse!()
  match rows.swap!(0, 4096)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  rows.reverse!()
  {observe}
  do print(rows.length())"
        );
        for last_use in [false, true] {
            let m = measure_with(&source, "4097\n", last_use);
            assert_eq!(m["allocations"], 1 + copies);
            assert_eq!(m["copiedBytes"], 4097 * 8 * copies);
            assert_eq!(m["inPlaceWrites"], 2 * 4096 + 2 - copies);
        }
    }
}

#[test]
fn rotate_skips_full_turns_and_writes_each_moved_row_once() {
    for (distance, save, observe, writes, copies) in [
        ("Int.max", "", "", 4096, 0),
        ("Int.min", "let old = rows", "discard old.length()", 0, 0),
        ("-1536", "let old = rows", "discard old.length()", 4096, 1),
    ] {
        let source = format!(
            "fn main()
  uses Console

  mut rows = Array(4096, 1)
  {save}
  rows.rotate!(0)
  rows.rotate!(rows.length())
  rows.rotate!(-4096)
  rows.rotate!({distance})
  {observe}
  do print(rows.length())"
        );
        for last_use in [false, true] {
            let m = measure_with(&source, "4096\n", last_use);
            assert_eq!(m["allocations"], 1 + copies);
            assert_eq!(m["poolHits"], 0);
            assert_eq!(m["copiedBytes"], 4096 * 8 * copies);
            assert_eq!(m["inPlaceWrites"], writes - copies);
        }
    }
}

#[test]
fn popping_unique_rows_reuses_capacity_and_empty_pop_does_not_detach() {
    let source = "fn main()
  fails Bounds, Overflow
  uses Console

  mut rows = Array(4096, 7)
  mut total = 0
  while rows.length() > 0
    try total += try rows.pop!().require(Bounds)
  do print(total)
  try rows.insert!(0, 9)
  do print(try rows.remove!(0))
  let saved = rows
  discard rows.pop!()
  do print(saved.length())
  do print(rows.length())";
    for last_use in [false, true] {
        let m = measure_with(source, "28672\n9\n0\n0\n", last_use);
        assert_eq!(m["allocations"], 1);
        assert_eq!(m["poolHits"], 0);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 4096 + 2);
    }
}

#[test]
fn truncating_and_clearing_unique_arrays_reuse_every_slot() {
    let source = "fn main()
  fails Bounds, Overflow
  uses Console

  mut rows = Array(4096, 7)
  try rows.truncate!(rows.length())
  try rows.truncate!(1024)
  do print(rows.length())
  rows.clear!()
  mut i = 0
  while i < 4096
    rows.append!(i)
    try i += 1
  do print(try rows.last().require(Bounds))
  rows.clear!()
  let empty = rows
  rows.clear!()
  try rows.truncate!(0)
  do print(empty.length())
  do print(rows.length())";
    for last_use in [false, true] {
        let memory = measure_with(source, "1024\n4095\n0\n0\n", last_use);
        assert_eq!(memory["allocations"], 1);
        assert_eq!(memory["poolHits"], 0);
        assert_eq!(memory["copiedBytes"], 0);
        assert_eq!(memory["inPlaceWrites"], 4096 + 3);
    }
}

#[test]
fn shortening_a_shared_array_copies_only_the_kept_prefix() {
    for (edit, keep) in [
        ("try rows.truncate!(3)", 3),
        ("try rows.truncate!(0)", 0),
        ("rows.clear!()", 0),
    ] {
        let source = format!(
            "fn main()
  fails Bounds
  uses Console

  mut rows = Array(16384, 7)
  let saved = rows
  {edit}
  do print(rows.length())
  do print(saved.length())
  do print(try saved.last().require(Bounds))"
        );
        for last_use in [false, true] {
            let memory = measure_with(&source, &format!("{keep}\n16384\n7\n"), last_use);
            assert_eq!(memory["allocations"], 2);
            assert_eq!(memory["poolHits"], 0);
            assert_eq!(memory["copiedBytes"], keep * 8);
            assert_eq!(memory["peakLiveBytes"], (16384 + keep) * 8);
            assert_eq!(memory["inPlaceWrites"], 0);
        }
    }
}

#[test]
fn shortening_rows_drops_the_removed_children_before_reusing_capacity() {
    let source = "type Row
  left: Array[Int]
  optional: Option[Array[Int]]
  right: Array[Int]

fn main()
  fails Bounds, Overflow
  uses Console

  mut rows = Array[Row](capacity: 3)
  mut i = 0
  while i < 128
    rows.append!(Row(left: Array(32, i), optional: Some(Array(16, i)), right: Array(8, i)))
    rows.append!(Row(left: Array(32, i), optional: None, right: Array(8, i)))
    rows.append!(Row(left: Array(32, i), optional: Some(Array(16, i)), right: Array(8, i)))
    try rows.truncate!(1)
    rows.append!(Row(left: Array(32, i), optional: Some(Array(16, i)), right: Array(8, i)))
    rows.clear!()
    try i += 1
  do print(rows.length())";
    for last_use in [false, true] {
        let memory = measure_with(source, "0\n", last_use);
        // One parent and exactly the eight children of the first three rows.
        assert_eq!(memory["allocations"], 9);
        assert_eq!(
            memory["peakLiveBytes"],
            8 * (3 * 4 + 3 * 32 + 2 * 16 + 3 * 8)
        );
        assert_eq!(memory["copiedBytes"], 0);
        assert_eq!(memory["inPlaceWrites"], 6 * 128);
    }
}

#[test]
fn failed_array_edits_do_not_detach_or_write_shared_storage() {
    let source = "fn early(mut _ rows: Array[Int])
  fails Bounds

  try rows.insert!(0, try rows.get(10).require(Bounds))

fn main()
  fails Bounds
  uses Console

  mut rows = Array(3, 7)
  let held = rows
  try rows.truncate!(rows.length())
  for index in [Int.min, -1, 4, 4294967296, Int.max]
    match rows.insert!(index, 9)
      Ok(_) -> do print(-1)
      Err(_) -> ()
    match rows.remove!(index)
      Ok(_) -> do print(-2)
      Err(_) -> ()
    match rows.truncate!(index)
      Ok(_) -> do print(-5)
      Err(_) -> ()
  match rows.remove!(rows.length())
    Ok(_) -> do print(-3)
    Err(_) -> ()
  match early(mut rows)
    Ok(_) -> do print(-4)
    Err(_) -> ()
  do print(held.length())
  do print(rows.length())";
    for last_use in [false, true] {
        let m = measure_with(source, "3\n3\n", last_use);
        assert_eq!(m["allocations"], 1);
        assert_eq!(m["poolHits"], 0);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 0);
    }
}

#[test]
fn popped_rows_release_each_child_before_the_slot_is_reused() {
    let source = "type Row
  mut left: Array[Int]
  next: Option[Array[Int]]
  right: Array[Int]

fn main()
  fails Bounds, Overflow
  uses Console

  mut rows = Array[Row](capacity: 1)
  mut i = 0
  while i < 1024
    rows.append!(Row(left: Array(32, i), next: Some(Array(16, i)), right: Array(8, i)))
    mut old = try rows.pop!().require(Bounds)
    try old.left.set!(0, 7)
    try i += 1
  do print(i)";
    for last_use in [false, true] {
        let m = measure_with(source, "1024\n", last_use);
        // Only the one-row reserve and the previous and current children
        // need storage. A write to the popped child must stay in place.
        assert!(m["allocations"] <= 7, "{m:?}");
        assert!(m["peakLiveBytes"] <= 8 * (4 + 2 * (32 + 16 + 8)), "{m:?}");
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 3 * 1024);
    }
}

#[test]
fn compact_detach_preserves_the_logical_length_on_fill_set_and_thaw() {
    for enabled in [true, false] {
        for action in [
            "rows.fill!(7)",
            "try rows.set!(0, 7)",
            "mut buffer = Buffer(rows)\n  buffer.fill!(7)\n  rows = Array(take buffer)",
        ] {
            let source = format!(
                "fn main()
  fails Bounds
  uses Console

  mut rows = Array[Int](capacity: 16384)
  rows.append!(1)
  let before = rows
  {action}
  rows.append!(9)
  do print(try before.first().require(Bounds))
  do print(try rows.first().require(Bounds))
  do print(try rows.last().require(Bounds))
  do print(rows.length())"
            );
            let m = measure_with(&source, "1\n7\n9\n2\n", enabled);
            assert!(m["peakLiveBytes"] <= (16384 + 1 + 4) * 8, "{m:?}");
        }
    }
}

#[test]
fn compound_array_rows_own_exactly_their_initialized_fields() {
    for enabled in [true, false] {
        let m = measure_with(
            include_str!("../examples/0.11/orders.panda"),
            "1\n🐼\n4\nred\n🐼\n4\nred\n2\n1\n2\n0\n",
            enabled,
        );
        assert_eq!(m["copiedBytes"], 2 * 6 * 8);
        let m = measure_with(
            include_str!("fixtures/nested_arrays.panda"),
            "10\n0\n🌍\n77\n1.5\n2.75\n1\n2\n",
            enabled,
        );
        assert_eq!(m["copiedBytes"], 2 * 4 * 8);
    }
}

#[test]
fn nested_array_storage_releases_partial_and_detached_children() {
    let source = r#"fn fail_text() -> String
  fails Bounds
  fail Bounds

fn unfinished(_ values: Array[String]) -> Array[String]
  fails Bounds
  [try values.get(0).require(Bounds), try fail_text()]

fn main()
  fails Bounds
  uses Console

  let values = ["a", "b"]
  mut copy = values
  try copy.set!(0, "x")
  match unfinished(copy)
    Ok(_) -> do print("unexpected")
    Err(_) -> do print(try values.get(0).require(Bounds))
  for item in copy
    do print(item)
    break"#;
    for optimize in [true, false] {
        measure_with(source, "a\nx\n", optimize);
    }
}

#[test]
fn text_handles_stay_live_across_array_detach_and_failing_writes() {
    let source = r#"fn main()
  fails Bounds, InputError
  uses Console

  let data = try do read_stdin()
  let original = [data, data]
  mut copy = original
  try copy.set!(0, "new")
  match copy.set!(-1, data)
    Ok(_) -> do print(-1)
    Err(_) -> ()
  do print(try original.get(0).require(Bounds))
  for word in copy
    do print(word)"#;
    for optimize in [true, false] {
        let mut output = vec![];
        let report = panda_lang::trace(source, "memory.panda", optimize)
            .unwrap()
            .execute_with_input("🐼".as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, "🐼\nnew\n🐼\n".as_bytes());
        check_sites(source, &report);
        assert_eq!(report["memory"]["liveBlocks"], 0, "{report}");
        assert_eq!(report["memory"]["liveBytes"], 0, "{report}");
    }
}

#[test]
fn map_remove_detaches_only_shared_columns_once_and_never_on_a_miss() {
    // Three initialized rows per column and sixteen slots, each an Int.
    for (snapshot, read, copies, bytes) in [
        ("table.length()", "snapshot", 0, 0),
        ("table.keys()", "snapshot.length()", 1, 3 * 8),
        ("table.values()", "snapshot.length()", 1, 3 * 8),
        ("table", "snapshot.length()", 3, (3 + 3 + 16) * 8),
    ] {
        let source = format!(
            r#"fn main()
  fails Bounds, Overflow
  uses Console

  mut table = Map[Int, Int]()
  table.set!(49, 1)
  table.set!(0, 2)
  table.set!(61, 3)
  let snapshot = {snapshot}
  discard table.remove!(66)
  do print(try table.remove!(49).require(Bounds))
  mut count = 0
  while count < 64
    let old = try table.remove!(0).require(Bounds)
    table.set!(0, old)
    try count += 1
  do print({read})
  do print(table.length())
  do print(try table.get(0).require(Bounds))
"#
        );
        for last_use in [false, true] {
            let mut output = vec![];
            let report = panda_lang::trace(&source, "memory.panda", last_use)
                .unwrap()
                .execute(&mut output)
                .unwrap();
            assert_eq!(output, b"1\n3\n2\n2\n");
            check_sites(&source, &report);
            let memory = &report["memory"];
            assert_eq!(memory["liveBlocks"], 0);
            assert_eq!(memory["liveBytes"], 0);
            assert_eq!(memory["allocations"], 3 + copies);
            assert_eq!(memory["copiedBytes"], bytes);
            assert_eq!(memory["poolHits"], 0);
            let removals = report["sites"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["operation"] == "remove!")
                .collect::<Vec<_>>();
            let [miss, first, repeated] = removals.as_slice() else {
                panic!("{report}");
            };
            assert_eq!(miss["executions"], 1);
            assert_eq!(miss["inPlaceWrites"], 0);
            assert_eq!(miss["allocations"], 0);
            assert_eq!(first["allocations"], copies);
            assert_eq!(first["copiedBytes"], bytes);
            assert_eq!(repeated["executions"], 64);
            assert_eq!(repeated["allocations"], 0);
            assert_eq!(repeated["copiedBytes"], 0);
        }
    }
}

#[test]
fn map_clear_detaches_only_shared_columns_and_skips_empty_tables() {
    // A shared key or value column needs only an empty header. A full map
    // snapshot also requires a new hash index with 16 slots.
    for (retain, read, blocks, bytes) in [
        ("table.length()", "saved", 0, 0),
        ("table.keys()", "saved.length()", 1, 16),
        ("table.values()", "saved.length()", 1, 16),
        ("table", "saved.length()", 3, 3 * 16 + 16 * 8),
    ] {
        let source = format!(
            "fn main()
  uses Console

  mut table = Map[Int, Int]()
  table.set!(49, 1)
  table.set!(0, 2)
  table.set!(61, 3)
  let saved = {retain}
  table.clear!()
  let empty = table
  table.clear!()
  do print({read})
  do print(empty.length())
  do print(table.contains?(61))"
        );
        for last_use in [false, true] {
            let mut output = vec![];
            let report = panda_lang::trace(&source, "memory.panda", last_use)
                .unwrap()
                .execute(&mut output)
                .unwrap();
            assert_eq!(output, b"3\n0\nfalse\n");
            check_sites(&source, &report);
            let memory = &report["memory"];
            assert_eq!(memory["liveBlocks"], 0);
            assert_eq!(memory["liveBytes"], 0);
            assert_eq!(memory["copiedBytes"], 0);
            assert_eq!(memory["poolHits"], 0);
            let clears = report["sites"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["operation"] == "clear!")
                .collect::<Vec<_>>();
            let [first, empty] = clears.as_slice() else {
                panic!("{report}");
            };
            assert_eq!(first["allocations"], blocks);
            assert_eq!(first["heapBytes"], bytes);
            assert_eq!(first["inPlaceWrites"], 3 - blocks);
            assert_eq!(empty["executions"], 1);
            assert_eq!(empty["allocations"], 0);
            assert_eq!(empty["inPlaceWrites"], 0);
        }
    }
}

#[test]
fn map_clear_reuses_all_three_columns_after_growth() {
    let source = "fn main()
  fails Bounds, Overflow
  uses Console

  mut table = Map[Int, Int]()
  mut round = 0
  while round < 4
    mut i = 0
    while i < 64
      table.set!(i, round)
      try i += 1
    do print(table.length())
    do print(try table.get(61).require(Bounds))
    table.clear!()
    try round += 1";
    for last_use in [false, true] {
        let memory = measure_with(source, "64\n0\n64\n1\n64\n2\n64\n3\n", last_use);
        // Only the first round acquires storage at capacities 8, 16, 32 and 64.
        assert_eq!(memory["allocations"] + memory["poolHits"], 4 * 3);
        assert_eq!(memory["copiedBytes"], 2 * (8 + 16 + 32) * 8);
    }
}

#[test]
fn nested_maps_keep_old_children_alive_during_rehash_and_rollback() {
    for last_use in [false, true] {
        measure_with(
            include_str!("fixtures/map_values.panda"),
            "first\nsecond\n2\n2.5\nmin\nmin\nchanged\ncollision\nmax\nmax\n102\n",
            last_use,
        );
        measure_with(
            include_str!("../examples/0.11/order_index.panda"),
            "Erica\n100\n2\n2\nMary\n550\n0\n1\n49.99\n550\n50.01\n",
            last_use,
        );
    }
}

#[test]
fn map_growth_and_failure_release_dynamic_keys() {
    use std::fmt::Write;
    let mut source = r#"fn edit(mut _ counts: Map[String, Int], _ key: String)
  fails Bounds

  counts.set!(key, 77)
  fail Bounds

fn main()
  fails Bounds, InputError
  uses Console

  let key = try do read_stdin()
  mut table = Map[String, Int]()
  table.set!(key, 0)
  let snapshot = table
"#
    .to_owned();
    for i in 0..95 {
        writeln!(source, "  table.set!(\"key{i}\", {i})").unwrap();
    }
    source.push_str(
        r#"  match edit(mut table, key)
    Ok(_) -> do print(-1)
    Err(_) -> do print(try table.get(key).require(Bounds))
  do print(try snapshot.get(key).require(Bounds))
  do print(table.length())
  table.set!(key, 33)
  do print(try table.get(key).require(Bounds))"#,
    );
    for optimize in [true, false] {
        let mut output = vec![];
        let report = panda_lang::trace(&source, "memory.panda", optimize)
            .unwrap()
            .execute_with_input("🌍\0".as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, b"0\n0\n96\n33\n");
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        check_sites(&source, &report);
    }
}

#[test]
fn direct_word_loops_allocate_only_for_consumed_words() {
    for optimize in [true, false] {
        let input = "a ".repeat(4096);
        let source = format!(
            r#"fn main()
  uses Console

  let text = "{input}"
  for item in text.words()
    do print(item)
    break"#
        );
        let early = measure_with(&source, "a\n", optimize);
        assert_eq!(early["copiedBytes"], 1);
        assert_eq!(early["allocations"], 1);
        let count = source.replace(
            "for item in text.words()\n    do print(item)\n    break",
            "do print(text.words().length())",
        );
        let counted = measure_with(&count, "4096\n", optimize);
        assert_eq!(counted["allocations"], 0);
        assert_eq!(counted["copiedBytes"], 0);
        let full = source.replace("do print(item)\n    break", "discard item.bytes().length()");
        let scanned = measure_with(&full, "", optimize);
        assert_eq!(scanned["copiedBytes"], 4096);
        assert_eq!(scanned["heapBytes"], early["heapBytes"]);
        assert_eq!(scanned["poolHits"], 4095);
        let all = source.replace(
            "for item in text.words()",
            "let items = text.words()\n  for item in items",
        );
        let collected = measure_with(&all, "a\n", optimize);
        assert_eq!(collected["copiedBytes"], 4096);
        assert_eq!(collected["allocations"], 4097);
    }
}

#[test]
fn dynamic_text_views_release_each_segment_on_all_exits() {
    let source = r#"fn first(_ text: String)
  fails Bounds
  uses Console

  for item in text.graphemes()
    do print(item)
    fail Bounds

fn main()
  fails InputError
  uses Console

  let text = try do read_stdin()
  let words = text.words()
  do print(words.length())
  do print(text.scalars().count())
  do print(text.graphemes().count())
  for item in words
    do print(item)
    break
  for scalar in text.scalars()
    do print(scalar)
  match do first(text)
    Ok(_) -> do print(0)
    Err(_) -> do print(1)"#;
    for optimize in [true, false] {
        let mut output = vec![];
        let report = panda_lang::trace(source, "memory.panda", optimize)
            .unwrap()
            .execute_with_input("e\u{301}　🐼".as_bytes(), &mut output)
            .unwrap();
        assert_eq!(
            output,
            "2\n4\n3\ne\u{301}\ne\n\u{301}\n　\n🐼\ne\u{301}\n1\n".as_bytes()
        );
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        assert_eq!(
            report["memory"]["allocations"].as_u64().unwrap()
                + report["memory"]["poolHits"].as_u64().unwrap(),
            9,
            "{report}"
        );
        check_sites(source, &report);
    }
}

#[test]
fn checked_dynamic_text_keeps_the_candidate_alive_until_validation_finishes() {
    let source = r#"fn valid?(_ s: String) => s.contains?("@")
type Email = String where valid?(@)
alias Contact = Email

fn main()
  fails InputError
  uses Console

  match Contact(try do read_stdin())
    Ok(v) ->
      match Email("a@b")
        Ok(expected) ->
          if v == expected
            do print(1)
          else
            do print(2)
        Err(_) -> do print(-1)
    Err(Invalid[Contact]) -> do print(0)"#;
    for optimize in [false, true] {
        for (input, expected) in [("a@b", "1\n"), ("熊猫@🐼", "2\n"), ("bad", "0\n")] {
            let mut out = vec![];
            let report = panda_lang::trace(source, "memory.panda", optimize)
                .unwrap()
                .execute_with_input(input.as_bytes(), &mut out)
                .unwrap();
            assert_eq!(out, expected.as_bytes());
            assert_eq!(report["memory"]["liveBlocks"], 0);
            assert_eq!(report["memory"]["liveBytes"], 0);
        }
    }
}

#[test]
fn allocation_guarantees_hold_with_optimization_disabled() {
    let source = r#"restrictions Realtime = HeapAlloc
fn edit(mut _ data: Buffer[Int])
  fails Bounds
  forbids Realtime

  try data.set!(0, 42)
fn first(_ data: View[Int]) -> Int
  fails Bounds
  forbids HeapAlloc

  try data.get(0).require(Bounds)
fn main()
  fails Bounds
  uses Console

  mut data = Buffer(1, 0)
  try edit(mut data)
  do print(try first(data.view()))"#;
    for optimize in [true, false] {
        let metrics = measure_with(source, "42\n", optimize);
        assert_eq!(metrics["allocations"], 1);
        assert_eq!(metrics["poolHits"], 0);
        assert_eq!(metrics["copiedBytes"], 0);
        assert_eq!(metrics["inPlaceWrites"], 1);
        let cow = source
            .replace("Buffer[Int]", "Array[Int]")
            .replace("Buffer(1, 0)", "Array(1, 0)");
        let error = compile_configured(&cow, true, optimize).unwrap_err();
        assert_eq!(error.code, panda_lang::Code::ALLOCATION);
    }
}

#[test]
fn reservations_do_not_copy_uninitialized_storage_or_retain_unused_initializers() {
    for optimize in [true, false] {
        let m = measure_with(
            include_str!("fixtures/dynamic_storage.panda"),
            "ok\nok\nok\nnew\nok\nok\n0\n1\n0\n-1\n0\n255\n-1\n-1\n0\n",
            optimize,
        );
        assert_eq!(m["copiedBytes"], 3 * 4 * 8);
        let m = measure_with(
            r#"type Pair
  name: String
  count: Int

fn main()
  fails Bounds
  uses Console

  mut rows = Array[Pair](capacity: 16384)
  rows.append!(Pair(name: "a", count: 7))
  let saved = rows
  try rows.set!(0, Pair(name: "b", count: 0))
  do print((try saved.get(0).require(Bounds)).name)
  do print((try rows.get(0).require(Bounds)).name)
  mut words = Array[Int](capacity: 16384)
  words.append!(3)
  let old = words
  try words.set!(0, 5)
  do print(try old.first().require(Bounds))
  do print(try words.last().require(Bounds))"#,
            "a\nb\n3\n5\n",
            optimize,
        );
        assert_eq!(m["copiedBytes"], (2 + 1) * 8);
    }
}

#[test]
fn rehash_rebuilds_slots_and_updating_a_shared_key_only_copies_values() {
    let source = r#"fn main()
  fails Bounds, Overflow
  uses Console

  mut counts = Map[Int, Int]()
  mut n = 0
  while n < 128
    counts.set!(n, n)
    try n += 1
  let before = counts
  counts.set!(77, 900)
  do print(try before.get(77).require(Bounds))
  do print(try counts.get(77).require(Bounds))"#;
    for optimize in [true, false] {
        let m = measure_with(source, "77\n900\n", optimize);
        let growth = 2 * (8 + 16 + 32 + 64) * 8;
        assert_eq!(m["copiedBytes"], growth + 128 * 8);
    }
}

#[test]
fn oversized_generic_json_reserves_no_fragment_storage() {
    let source = r#"use std.json

fn main()
  uses Console

  let values = Array(65536, true)
  match json.encode(values)
    Ok(_) -> do print(-1)
    Err(_) -> do print(1)"#;
    for last_use in [false, true] {
        let m = measure_with(source, "1\n", last_use);
        assert_eq!(m["allocations"], 1);
        assert_eq!(m["inPlaceWrites"], 0);
    }
}

#[test]
fn generic_json_stops_appending_when_fragments_exhaust_the_wire_limit() {
    let source = r#"use std.json

type Chunk
  pub text: String

extend Chunk as json.Encodable
  derive

fn main()
  uses Console

  let chunks = Array(256, Chunk(text: "PAYLOAD"))
  match json.encode(chunks)
    Ok(_) -> do print(-1)
    Err(problem) -> do print(problem.path())"#
        .replace("PAYLOAD", &"x".repeat(128 * 1024));
    let m = measured(&source, "$\n");
    // The 128th fragment already exceeds 16 MiB with field names and
    // punctuation. No later chunk needs to be encoded or retained.
    assert_eq!(m["inPlaceWrites"], 127);
    assert!(m["peakLiveBytes"] < 19 * 1024 * 1024);
}

#[test]
fn validating_an_existing_json_value_does_not_create_a_guest_copy() {
    let source = r#"use std.json

fn main()
  fails json.DecodeError
  uses Console

  try json.validate("[1e400]")
  do print(try json.decode[Int](" 42 "))
  match json.decode[Int]("1x")
    Ok(_) -> do print(-1)
    Err(_) -> do print(0)"#;
    for last_use in [false, true] {
        let m = measure_with(source, "42\n0\n", last_use);
        assert_eq!(m["allocations"], 0);
        assert_eq!(m["poolHits"], 0);
    }
}

#[test]
fn typed_json_arrays_reserve_the_known_count_in_both_directions() {
    let wire = (0..80)
        .map(|i| format!(r#"{{"n":{i}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let source = format!(
        r#"use std.json

type Sample
  pub init
  pub n: Int

extend type Sample as json.Decodable
  derive

extend Sample as json.Encodable
  derive

fn main()
  fails json.DecodeError, json.EncodeError
  uses Console

  let items = try json.decode[Array[Sample]]({:?})
  do print(try json.encode(items))
"#,
        format!("[{wire}]")
    );
    for last_use in [false, true] {
        let totals = measure_with(&source, &format!("[{wire}]\n"), last_use);
        assert_eq!(totals["copiedBytes"], 0);
        assert!(totals["inPlaceWrites"] >= 160);
    }
}

#[test]
fn varying_capacities_use_bounded_size_classes_and_report_physical_heap_bytes() {
    let m = measured(
        include_str!("fixtures/variable_capacity.panda"),
        "8390656\n",
    );
    let payload = (1..=64).sum::<u64>() + (3..=8).map(|n| (9..=16).sum::<u64>() << n).sum::<u64>();
    assert_eq!(m["peakLiveBytes"], 4096 * 8);
    assert_eq!(m["allocations"], 64 + 6 * 8);
    assert_eq!(m["poolHits"], 4096 - 112);
    assert_eq!(m["heapBytes"], payload * 8 + 112 * 16);
    assert_eq!(m["copiedBytes"], 0);
}

#[test]
fn the_last_record_must_fit_as_a_complete_row_in_rounded_storage() {
    // 25 triples reserve 75 words, rounded to 80. Row 26 fits, row 27
    // needs 81 words. Only the first 26 rows are moved during growth.
    let m = measured(include_str!("fixtures/odd_rows.panda"), "26\n42\n☕\n903\n");
    assert_eq!(m["copiedBytes"], 26 * 3 * 8);
}

#[test]
fn rounding_is_bounded_and_large_allocations_keep_the_exact_word_count() {
    for (count, capacity) in [
        (0, 0),
        (64, 64),
        (65, 72),
        (73, 80),
        (129, 144),
        (131071, 131072),
        (131072, 131072),
        (131073, 131073),
    ] {
        let m = measured(
            &format!(
                "fn main()
  uses Console

  let a = Array[Int](capacity: {count})
  do print(a.length())"
            ),
            "0\n",
        );
        assert_eq!(m["heapBytes"], capacity * 8 + 16);
        assert_eq!(m["peakLiveBytes"], capacity * 8);
    }
}

#[test]
fn collisions_preserve_disjoint_blocks_and_every_initialized_byte() {
    // 32 and 176 words have the same bucket. A mismatched block must
    // remain linked, and its contents must never be exposed to a reader.
    let source = "fn scratch(_ count: Int) -> Int
  fails Bounds

  let items = try Array(count, count)
  try items.last().require(Bounds)
fn main()
  fails Bounds
  uses Console

  for n in [32, 175, 32, 176, 176, 32]
    do print(try scratch(n))";
    let m = measured(source, "32\n175\n32\n176\n176\n32\n");
    assert_eq!(m["allocations"], 2);
    assert_eq!(m["heapBytes"], (32 + 176) * 8 + 2 * 16);
    assert_eq!(m["poolHits"], 4);
}

#[test]
fn typed_views_hold_children_and_detach_only_initialized_rows() {
    for last_use in [true, false] {
        let bounds = measure_with(
            include_str!("fixtures/typed_bounds.panda"),
            "1\n0\n2\n3\n4\ninitial\nfresh\nfresh\nfresh\nafter\n3\n7\n7\n1.5\n1.5\n",
            last_use,
        );
        assert_eq!(bounds["copiedBytes"], 0);
        let source = include_str!("fixtures/typed_storage.panda");
        measure_with(
            source,
            "γ\n2.75\n🐼\n22\n11\n22\n11\none\nnew\nnew\none\ntwo\n",
            last_use,
        );
        let mut output = vec![];
        let trace = panda_lang::trace(source, "memory.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        let mut copied = Vec::new();
        for site in trace["sites"].as_array().unwrap() {
            match site["operation"].as_str().unwrap() {
                "thaw" => copied.push(site["copiedBytes"].as_u64().unwrap()),
                "fill!" | "set!" => assert_eq!(site["copiedBytes"], 0),
                _ => {}
            }
        }
        // Each of four records owns two handles alongside one Int and a
        // two-word Decimal. The other shared allocation has two Strings.
        copied.sort();
        assert_eq!(copied, [2 * 8, 4 * 5 * 8]);
    }
}

#[test]
fn fixed_storage_moves_and_slices_have_no_hidden_heap_work() {
    let program = r#"type Point
  x: Int
  y: Int

fn freeze[T](take _ data: Buffer[T]) -> Array[T]
  forbids HeapAlloc

  Array(take data)

fn main()
  fails Bounds
  uses Console

  mut data = Buffer(32, Point(x: 4, y: 1))
  let region = try data.view(1..31)
  let value = try region.get(2).require(Bounds)
  try data.set!(0, value)
  data.fill!(value)
  let rows = freeze(take data)
  let part = try rows.view(0..1)
  do print((try part.get(0).require(Bounds)).x)"#;
    for last_use in [true, false] {
        let m = measure_with(program, "4\n", last_use);
        assert_eq!(m["allocations"], 1);
        assert_eq!(m["poolHits"], 0);
        assert_eq!(m["copiedBytes"], 0);
        assert_eq!(m["inPlaceWrites"], 2);
    }
}

#[test]
fn library_sites_exclude_nested_user_comparator_allocations() {
    let source = r#"use std.collections

type Box
  rank: Int

extend type Box as collections.Ordered
  fn before?(_ left: Box, _ right: Box)
    let inner = collections.sorted([left.rank, right.rank])
    let digits = Array(1, inner)
    digits.length() > 0 and left.rank < right.rank

fn main()
  uses Console

  let rows = [Box(rank: 3), Box(rank: 1), Box(rank: 2)]
  let result = collections.sorted(rows)
  for item in result
    do print(item.rank)
  for value in collections.unique([3, 3, 7])
    do print(value)
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let trace = panda_lang::trace(source, "memory.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"1\n2\n3\n3\n7\n");
        check_sites(source, &trace);
        let sites = trace["sites"].as_array().unwrap();
        let calls = |name: &str| {
            sites
                .iter()
                .filter(|s| s["operation"] == name)
                .map(|s| s["executions"].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(calls("sorted"), [4, 1]);
        assert_eq!(calls("new"), [4]);
        assert_eq!(calls("unique"), [1]);
        let site = sites
            .iter()
            .find(|s| s["operation"] == "sorted" && s["executions"] == 1)
            .unwrap();
        // Only the workspace and a possible input detachment belong here.
        assert!(site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap() <= 2);
    }
}

#[test]
fn shared_arguments_hold_snapshots_only_as_long_as_the_call_needs_them() {
    for last_use in [true, false] {
        let metrics = measure_with(
            include_str!("fixtures/shared_inputs.panda"),
            "23\n90\n1\n2\n7\n7\n10\n",
            last_use,
        );
        // The child of the temporary page becomes unique. The child of
        // the saved archive must still detach before its first change.
        assert_eq!(metrics["copiedBytes"], 32 * 8);
    }
}

#[test]
fn projected_results_retain_the_selected_field_without_retaining_its_siblings() {
    let source = r#"type Columns
  keys: Array[Int]
  amounts: Array[Int]
  counts: Array[Int]

fn amounts(_ data: Columns) -> Array[Int]
  forbids HeapAlloc

  data.amounts

fn main()
  uses Console

  let data = Columns(keys: Array(16, 1), amounts: Array(16, 2), counts: Array(16, 3))
  for i in Array(64, 0)
    let selected = amounts(data)
    discard selected.get(i)
  do print(data.keys.length())
  do print(data.counts.length())
  do print(data.amounts.length())
"#;
    for last_use in [true, false] {
        let memory = measure_with(source, "16\n16\n16\n", last_use);
        assert_eq!(memory["retains"], 64);
        assert_eq!(memory["allocations"], 4);
        assert_eq!(memory["copiedBytes"], 0);
    }
}

#[test]
fn repeated_map_lookups_borrow_the_index_keys_and_values() {
    let source = r#"fn main()
  fails Bounds
  uses Console

  mut totals = Map[Int, Int]()
  totals.set!(5, 7)
  for key in Array(4096, 5)
    let old = try totals.get(key).require(Bounds)
    totals.set!(key, old)
  do print(try totals.get(5).require(Bounds))
"#;
    for last_use in [true, false] {
        let metrics = measure_with(source, "7\n", last_use);
        assert_eq!(metrics["retains"], 0);
        assert_eq!(metrics["copiedBytes"], 0);
    }
}

#[test]
fn simple_indices_borrow_and_last_reads_release_nested_owners() {
    let repeat = r#"fn main()
  fails Bounds
  uses Console

  let data = Array(1024, 7)
  for i in Array(4096, 3)
    discard try data.get(i).require(Bounds)
  do print(data.length())
"#;
    for last_use in [true, false] {
        let reads = measure_with(repeat, "1024\n", last_use);
        assert_eq!(reads["retains"], 0);
        assert_eq!(reads["releases"], 2);
        let m = measure_with(
            include_str!("fixtures/index_order.panda"),
            "7\n99\n11\n",
            last_use,
        );
        assert_eq!(m["copiedBytes"], if last_use { 0 } else { 32 * 8 });
    }
}

#[test]
fn exclusive_array_growth_moves_handles_and_pop_transfers_the_only_reference() {
    let source = include_str!("fixtures/owned_array.panda");
    for optimize in [false, true] {
        let totals = measure_with(source, "9\n9\n42\n2\n0\n255\nsame\n", optimize);
        // Two growths copy 4 + 8 handles. The nine 8 KiB payloads stay in place.
        assert_eq!(totals["copiedBytes"], (4 + 8) * 8);
        assert_eq!(totals["retains"], 0);
        let report = panda_lang::trace(source, "memory.panda", optimize)
            .unwrap()
            .execute(Vec::new())
            .unwrap();
        let pops: Vec<_> = report["sites"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|site| site["operation"] == "pop!" && site["executions"] == 1)
            .collect();
        assert_eq!(pops.len(), 6);
        assert_eq!(
            pops.iter()
                .filter(|site| site["inPlaceWrites"] == 0)
                .count(),
            1
        );
        assert!(
            pops.iter()
                .all(|site| site["allocations"] == 0 && site["copiedBytes"] == 0)
        );
    }
}
