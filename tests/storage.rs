use panda_lang::{check, compile_with_profile, execute_profiled};
use std::collections::BTreeMap;

fn measured(source: &str, expected: &str) -> BTreeMap<String, u64> {
    let wasm = compile_with_profile(source, true)
        .unwrap_or_else(|err| panic!("{}", err.render("memory.panda", source)));
    let mut out = vec![];
    let metrics = execute_profiled(&wasm, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    assert_eq!(metrics["liveBlocks"], 0, "{metrics:?}");
    assert_eq!(metrics["liveBytes"], 0, "{metrics:?}");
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
        "mut data = Array(4, 0)
saved = data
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
        "mut data = Array(2, 7)
saved = data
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
            "mut data = Array(2, 5)
saved = data
match data.set!({index}, 9)
  Ok(_) -> do print(-1)
  Err(reason) ->
    match reason
      Bounds -> do print(1)
match data.get({index})
  Ok(n) -> do print(n)
  Err(_) -> do print(2)
for x in data
  do print(x)
do print(saved.length())"
        );
        let metrics = measured(&program, "1\n2\n5\n5\n2\n");
        assert_eq!(metrics["allocations"], 1);
        assert_eq!(metrics["copiedBytes"], 0);
    }
    measured(
        "empty = Array(0, 0)\ndo print(empty.length())\nmatch empty.get(0)\n  Ok(n) -> do print(n)\n  Err(_) -> do print(-1)",
        "0\n-1\n",
    );
    for source in [
        "Array(-1, 0)",
        "n = 5\nArray(n, 0)",
        "Array(16777217, 0)",
        "a = []\na.fill!(2)",
    ] {
        assert!(check(source).is_err(), "{source}");
    }
}

#[test]
fn failed_mutations_discard_the_callees_copy() {
    measured(
        "fn update(mut data: Array[Int])
  fails Bounds
  try data.set!(0, 100)
  try data.set!(3, 200)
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
  Bundle(Array(4, 6), 8, Array(2, 3))

fn choose(b: Bundle, index: Int) -> Int
  b.n

fn read() -> Int
  fails Overflow
  for n in bundle().left
    if n > 0
      choose(bundle(), try (Int.max + 1))
      break
  0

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
  first: Array[Int]
  second: Array[Int]
fn copy(data: Pair) -> Pair
  fails Overflow
  data
original = Pair(Array(2, 5), Array(1, 8))
saved = copy(original)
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
        "mut a = Array(4, 8)
for n in a
  do print(n)
  a.fill!(2)
  scratch = Array(10000, n)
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
  try Array(8, 3).get(try (Int.max + 1))
match read()
  Ok(n) -> do print(n)
  Err(_) -> do print(9)",
        "9\n",
    );
}
