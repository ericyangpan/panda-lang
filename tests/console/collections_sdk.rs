use super::{Program, check, trace};
use panda_lang::Code;
use std::fmt::Write;

#[test]
fn frequencies_and_ordering_match_independent_models_on_all_hosts() {
    let program = Program::new(
        r#"use std.collections
  Ordered
  frequencies
  sorted?
  unique?
  duplicates
use std.json

fn count[T](items: Array[T]) -> Map[T, Int]
  frequencies(items)

fn ascending?[T: Ordered](items: Array[T])
  sorted?(items)

fn repeated[T](items: Array[T]) -> Array[T]
  duplicates(items)

fn distinct?[T](items: Array[T])
  unique?(items)

fn main()
  fails InputError, json.DecodeError, Bounds
  uses Console

  let batches = try json.decode[Array[Array[Int]]](try do read_stdin())
  for items in batches
    let counts = count(items)
    do print(counts.length())
    for item in counts
      do print(item)
      do print(try counts.get(item).require(Bounds))
    do print(distinct?(items))
    for item in repeated(items)
      do print(item)
    if ascending?(items)
      do print("yes")
    else
      do print("no")
"#,
    );
    // Exhaust the short inputs including every possible tie and inversion.
    let mut cases = vec![];
    for size in 0..=5 {
        for mut i in 0..3usize.pow(size) {
            let mut items = vec![];
            for _ in 0..size {
                items.push([i64::MIN, 0, i64::MAX][i % 3]);
                i /= 3;
            }
            cases.push(items);
        }
    }
    cases.push(vec![49, 61, 66, 61, 66, 49, 66]);
    cases.push((0..257).collect());
    cases.push((0..257).chain((0..257).rev().step_by(3)).collect());
    cases.push(vec![-7; 4096]);
    cases.push((0..1024).map(|i| i % 257 * 4096).collect());
    let mut expected = String::new();
    for items in &cases {
        let mut keys = vec![];
        for key in items {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        writeln!(expected, "{}", keys.len()).unwrap();
        let mut repeated = vec![];
        for key in keys {
            let count = items.iter().filter(|&x| x == key).count();
            writeln!(expected, "{key}\n{count}").unwrap();
            if count > 1 {
                repeated.push(key);
            }
        }
        writeln!(expected, "{}", repeated.is_empty()).unwrap();
        for key in repeated {
            writeln!(expected, "{key}").unwrap();
        }
        expected.push_str(if items.is_sorted() { "yes\n" } else { "no\n" });
    }
    program.verify(&serde_json::to_vec(&cases).unwrap(), &expected, None);
}

#[test]
fn generic_keys_and_orderings_preserve_snapshots_and_exact_text() {
    let source = r#"use std.collections
use std.json

type Id = String

type State
  On
  Off

type Entry
  rank: Int
  name: String

extend type Entry as collections.Ordered
  fn before?(left: Entry, right: Entry)
    left.rank > right.rank

fn ordered?[T: collections.Ordered](items: Array[T])
  collections.sorted?(items)

fn multiplicity[T](items: Array[T], key: T) -> Int
  match collections.frequencies(items).get(key)
    Some(n) -> n
    None -> 0

fn main()
  fails Bounds, json.EncodeError
  uses Console

  let names = ["🐼", "é", "é", "", "🐼", "a\0", "é"]
  mut counts = collections.frequencies(names)
  let snapshot = counts
  counts.set!("🐼", 12)
  do print(try json.encode(snapshot))
  do print(try counts.get("🐼").require(Bounds))
  do print(try json.encode(names))
  do print(multiplicity([On, On, Off], On))
  do print(multiplicity([true, false, false], false))
  do print(multiplicity([Id("a"), Id("b"), Id("a")], Id("a")))
  do print(multiplicity[Int]([], 7))
  do print(collections.unique?(["é", "é", "", "a\0", "a"]))
  do print(try json.encode(collections.duplicates(names)))
  do print(try json.encode(collections.duplicates[Bool]([])))
  do print(try json.encode(collections.duplicates([true, false, false, true])))
  do print(collections.unique?([On, Off]))
  do print((try collections.duplicates([On, Off, On]).first().require(Bounds)) == On)
  let ids = [Id("a"), Id("b"), Id("b"), Id("a")]
  do print(collections.unique?(ids))
  do print((try collections.duplicates(ids).first().require(Bounds)) == Id("a"))
  let first = Entry(rank: 2, name: "b")
  let tie = Entry(rank: 2, name: "a")
  let last = Entry(rank: 1, name: "c")
  for result in [ordered?([first, tie, last]), ordered?([last, first]), ordered?([1d, 1.0d, 1.1d]), ordered?(["🐼", "a"]), collections.sorted?[Int]([])]
    do print(try json.encode(result))
"#;
    let expected = r#"{"🐼":2,"é":2,"é":1,"":1,"a\u0000":1}
12
["🐼","é","é","","🐼","a\u0000","é"]
2
2
2
0
true
["🐼","é"]
[]
[true,false]
true
true
false
true
true
false
true
false
true
"#;
    Program::new(source).verify(b"", expected, None);
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "collections.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn unsupported_map_keys_report_the_public_call_after_specialization() {
    for (items, ty) in [
        ("[1.5]", "Float"),
        ("[1d]", "Decimal"),
        ("[[1], [2]]", "Array[Int]"),
        ("[Some(4)]", "Option[Int]"),
        ("[Map[Int, Bool]()]", "Map[Int, Bool]"),
        ("[Entry(id: 1)]", "Entry"),
        ("[Tagged(1)]", "Tag"),
    ] {
        for op in [
            "frequencies",
            "unique",
            "unique?",
            "duplicates",
            "union",
            "intersection",
            "difference",
            "symmetric_difference",
            "subset?",
            "disjoint?",
        ] {
            let args = if matches!(op, "frequencies" | "unique" | "unique?" | "duplicates") {
                "items"
            } else {
                "items, items"
            };
            let source = format!(
                r#"use std.collections

type Entry
  id: Int

type Tag
  Tagged(value: Int)

fn distinct[T](items: Array[T])
  discard collections.{op}({args})

fn main()
  distinct({items})
"#
            );
            let error = check(&source).unwrap_err();
            assert_eq!(error.code, Code::TYPE, "{items}: {error:?}");
            assert_eq!(
                &source[error.span.start..error.span.end],
                format!("collections.{op}")
            );
            let data = error.json("key.panda");
            assert_eq!(data["requested"], ty);
            assert_eq!(data["constraint"], "mapKey");
            assert_eq!(data["enclosingFunction"]["name"], "distinct");
        }
    }
}

#[test]
fn collection_contracts_reject_invalid_calls_and_unbounded_comparisons() {
    for (expr, code, at) in [
        (
            "collections.sorted?[Bool]([true])",
            Code::TYPE,
            "collections.sorted?",
        ),
        (
            "collections.frequencies([1d])",
            Code::TYPE,
            "collections.frequencies",
        ),
        (
            "collections.frequencies[Int, Int]([1])",
            Code::ARITY,
            "collections.frequencies",
        ),
        (
            "collections.sorted?(other_items: [1])",
            Code::LABEL,
            "other_items",
        ),
        ("collections.unique?([1], [1])", Code::ARITY, "unique?"),
        (
            "collections.duplicates(other_items: [1])",
            Code::LABEL,
            "other_items",
        ),
        ("do collections.unique?([1])", Code::PURE, "do"),
        ("try collections.duplicates([1])", Code::PROPAGATION, "try"),
        (
            "collections.selected_keys([1], 1)",
            Code::IMPORT,
            "selected_keys",
        ),
        ("collections.union([1], [\"x\"])", Code::TYPE, "\"x\""),
        (
            "collections.difference(other_left: [1], [2])",
            Code::LABEL,
            "other_left",
        ),
        ("collections.intersection([1])", Code::ARITY, "intersection"),
        (
            "collections.symmetric_difference([1], [true])",
            Code::TYPE,
            "true",
        ),
        (
            "collections.symmetric_difference([1])",
            Code::ARITY,
            "symmetric_difference",
        ),
        (
            "collections.symmetric_difference([1], other_right: [2])",
            Code::LABEL,
            "other_right",
        ),
        ("collections.subset?([1], [true])", Code::TYPE, "true"),
        ("collections.disjoint?([1])", Code::ARITY, "disjoint?"),
        (
            "collections.subset?(other_left: [1], [2])",
            Code::LABEL,
            "other_left",
        ),
        (
            "collections.disjoint_keys?([1], [2])",
            Code::IMPORT,
            "disjoint_keys?",
        ),
        ("collections.key_set([1])", Code::IMPORT, "key_set"),
        ("try collections.frequencies([1])", Code::PROPAGATION, "try"),
        ("do collections.sorted?([1])", Code::PURE, "do"),
        (
            "collections.frequencies([1]).get(\"x\")",
            Code::TYPE,
            "\"x\"",
        ),
        (
            "collections.sorted?(numbers.view())",
            Code::TYPE,
            "numbers.view",
        ),
    ] {
        let source =
            format!("use std.collections\nfn main()\n  let numbers = [1]\n  discard {expr}");
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, code, "{expr}: {error:?}");
        assert_eq!(&source[error.span.start..error.span.end], at, "{expr}");
    }
    let source = "use std.collections\nfn bad?[T](items: Array[T])\n  collections.sorted?(items)";
    let error = check(source).unwrap_err();
    assert!(error.message.contains("std.collections.Ordered"));
    assert_eq!(&source[error.span.start..error.span.end], "items");
    for name in ["sorted?", "frequencies", "unique?", "duplicates"] {
        let source = format!("fn main()\n  discard {name}([1])");
        assert_eq!(check(&source).unwrap_err().code, Code::UNKNOWN);
    }
}

#[test]
fn allocation_checks_and_profiles_include_only_reached_comparisons() {
    let source = r#"use std.collections

type Entry
  rank: Int

extend type Entry as collections.Ordered
  fn before?(left: Entry, right: Entry)
    let scratch = Array(1, left.rank)
    scratch.length() == 1 and left.rank < right.rank

fn ordered?(rows: Array[Entry])
  collections.sorted?(rows)

fn ascending?(items: Array[Int])
  forbids HeapAlloc

  collections.sorted?(items)

fn main()
  let entries = [Entry(rank: 1), Entry(rank: 2), Entry(rank: 1), Entry(rank: 0)]
  discard ordered?(entries)
  discard ascending?([0, 0, 3])
  discard collections.frequencies([1, 2, 3, 1])
"#;
    for last_use in [true, false] {
        let report = trace(source, "collections.panda", last_use)
            .unwrap()
            .execute(std::io::sink())
            .unwrap();
        let sites = report["sites"].as_array().unwrap();
        for (op, calls, label) in [
            ("frequencies", 1, "collections.frequencies"),
            ("new", 2, "Array(1, left.rank)"),
        ] {
            let site = sites.iter().find(|s| s["operation"] == op).unwrap();
            assert_eq!(site["executions"], calls, "{sites:?}");
            assert_eq!(site["location"]["startByte"], source.find(label).unwrap());
        }
        assert_eq!(report["memory"]["liveBlocks"], 0);
    }
    let with_cost = source.replace("Array[Entry])\n", "Array[Entry])\n  forbids HeapAlloc\n\n");
    let error = check(&with_cost).unwrap_err();
    assert_eq!(error.code, Code::ALLOCATION);
    assert_eq!(&with_cost[error.span.start..error.span.end], "Array");
    let error = check("use std.collections\nfn count(items: Array[Int])\n  forbids HeapAlloc\n\n  discard collections.frequencies(items)").unwrap_err();
    assert_eq!(error.code, Code::ALLOCATION);
    assert_eq!(
        error.json("cost.panda")["callPath"][1],
        "std.collections.frequencies"
    );
}

#[test]
fn dependency_generics_resolve_the_callers_ordering_and_key_type_on_all_hosts() {
    use panda_lang::project::{create, edit_dependency};
    use std::fs;

    let work = tempfile::tempdir().unwrap();
    let lib = work.path().join("reports");
    let app = work.path().join("consumer");
    create(&lib, true).unwrap();
    create(&app, false).unwrap();
    fs::write(
        lib.join("src/summary.panda"),
        r#"use std.collections
  Ordered
  frequencies
  sorted?
  difference
  symmetric_difference

pub fn unmatched[T](left: Array[T], right: Array[T]) -> Array[T]
  symmetric_difference(left, right)

pub fn excluded[T](left: Array[T], right: Array[T]) -> Array[T]
  difference(left, right)

pub fn tally[T](items: Array[T]) -> Map[T, Int]
  frequencies(items)

pub fn ordered?[T: Ordered](items: Array[T])
  sorted?(items)
"#,
    )
    .unwrap();
    fs::write(
        app.join("src/main.panda"),
        r#"use reports
use std.collections.Ordered

type Rank
  number: Int

extend type Rank as Ordered
  fn before?(left: Rank, right: Rank)
    left.number > right.number

type Id = Int

fn main()
  fails Bounds
  uses Console

  let counts = reports.tally([Id(5), Id(1), Id(5)])
  do print(try counts.get(Id(5)).require(Bounds))
  let ids = reports.excluded([Id(5), Id(1), Id(1)], [Id(5)])
  do print((try ids.first().require(Bounds)) == Id(1))
  let other = reports.unmatched([Id(1), Id(1)], [Id(3), Id(1)])
  do print((try other.first().require(Bounds)) == Id(3))
  let rows = [Rank(number: 9), Rank(number: 3), Rank(number: 3)]
  if reports.ordered?(rows) and reports.ordered?(rows.reversed()) == false
    do print("descending")
"#,
    )
    .unwrap();
    edit_dependency(&app, "reports", Some(("../reports", "*"))).unwrap();
    Program::build(work, app).verify(b"", "2\ntrue\ntrue\ndescending\n", None);
}

#[test]
fn deduplication_reuses_the_key_column_and_skips_writes_to_known_keys() {
    let source = r#"use std.collections

fn main()
  fails InputError, Bounds
  uses Console

  let input = try do read_stdin()
  mut words = input.words()
  let distinct = collections.unique(words)
  let counts = collections.frequencies(words)
  if words.length() > 0
    try words.set!(0, "changed")
  for name in distinct
    do print(name)
    do print(try counts.get(name).require(Bounds))
"#;
    let program = Program::new(source);
    program.verify(b"", "", None);
    program.verify(b"solo", "solo\n1\n", None);
    let keys: Vec<_> = (0..33)
        .map(|i| format!("{}{}", "熊猫".repeat(32), i * 19 % 33))
        .collect();
    let input = vec![keys.join(" "); 7].join(" ");
    let expected: String = keys.iter().map(|key| format!("{key}\n7\n")).collect();
    program.verify(input.as_bytes(), &expected, None);
    for last_use in [true, false] {
        let mut output = Vec::new();
        let report = trace(source, "collections.panda", last_use)
            .unwrap()
            .execute_with_input(input.as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        let sites = report["sites"].as_array().unwrap();
        let stats = |name: &str| {
            let site = sites.iter().find(|site| site["operation"] == name).unwrap();
            let get = |key: &str| site[key].as_u64().unwrap();
            (
                get("allocations") + get("poolHits"),
                get("copiedBytes"),
                get("inPlaceWrites"),
            )
        };
        let (blocks, copied, writes) = stats("unique");
        let (count_blocks, count_copied, count_writes) = stats("frequencies");
        assert_eq!((blocks, copied), (count_blocks, count_copied));
        assert!(copied > 0);
        // Both maps grow alike. Only counting writes once per duplicate.
        assert_eq!(count_writes, writes + 6 * keys.len() as u64);
    }
}

#[test]
fn unique_predicate_stops_early_and_duplicates_marks_each_repeated_key_once() {
    let source = r#"use std.collections

fn main()
  fails InputError, Bounds
  uses Console

  let key = try do read_stdin()
  do print(collections.unique?[String]([]))
  do print(collections.unique?([key]))
  do print(collections.unique?([key, key, "b", "c", "d"]))
  mut input = [key, "b", "b", key, "b"]
  mut both = collections.duplicates(input)
  input.append!("c")
  let partial = collections.duplicates(input)
  try both.set!(0, "changed")
  do print(try input.first().require(Bounds))
  try input.set!(0, "edited")
  do print(try partial.first().require(Bounds))
  do print(try partial.last().require(Bounds))
  do print(both.length())
  do print(partial.length())
"#;
    let expected = "true\ntrue\nfalse\na\na\nb\n2\n2\n";
    Program::new(source).verify(b"a", expected, None);
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "duplicates.panda", last_use)
            .unwrap()
            .execute_with_input(b"a".as_slice(), &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        let sites = report["sites"].as_array().unwrap();
        // Three writes insert a key. The first duplicate marks one row.
        // Only the partial result needs a fourth block and two output writes.
        for ((offset, _), (op, blocks, writes)) in source.match_indices("collections.").zip([
            ("unique?", 0, 0),
            ("unique?", 0, 0),
            ("unique?", 3, 3),
            ("duplicates", 3, 8),
            ("duplicates", 4, 13),
        ]) {
            let site = sites
                .iter()
                .find(|s| s["location"]["startByte"] == offset)
                .unwrap();
            assert_eq!(site["operation"], op);
            assert_eq!(site["executions"], 1);
            assert_eq!(site["copiedBytes"], 0);
            assert_eq!(
                site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap(),
                blocks
            );
            assert_eq!(site["inPlaceWrites"], writes);
        }
    }
}

#[test]
fn set_operations_match_first_occurrence_order_on_all_hosts() {
    let program = Program::new(
        r#"use std.collections
  union
  intersection
  difference
  symmetric_difference
  subset?
  disjoint?
use std.json

type key_set = Int

type State
  On
  Off

fn disjoint_keys?(n: Int) => n == 0

fn compare[T](left: Array[T], right: Array[T]) -> Array[Array[T]]
  [union(left, right), intersection(left, right), difference(left, right), symmetric_difference(left, right)]

fn predicates[T](left: Array[T], right: Array[T]) -> Array[Bool]
  [subset?(left, right), disjoint?(left, right)]

fn main()
  fails InputError, Bounds, json.DecodeError, json.EncodeError
  uses Console

  let pairs = try json.decode[Array[Array[Array[Int]]]](try do read_stdin())
  for pair in pairs
    let left = try pair.first().require(Bounds)
    let right = try pair.last().require(Bounds)
    do print(try json.encode(compare(left, right)))
    do print(try json.encode(predicates(left, right)))
  do print(try json.encode(compare(["🐼", "", "a\0", "é", "🐼"], ["é", "🐼", "é", "🐼"])))
  do print(try json.encode(compare([true, false, true], [false, false])))
  do print(try json.encode(union[String]([], ["a", "a"])))
  do print(try json.encode(symmetric_difference[Int]([], [])))
  let states = symmetric_difference([On, On], [On, Off, Off])
  do print((try states.first().require(Bounds)) == Off)
  let codes = symmetric_difference([key_set(3), key_set(1)], [key_set(3), key_set(2)])
  do print((try codes.last().require(Bounds)) == key_set(2))
  do print(try json.encode(predicates(["🐼", "", "a\0", "🐼"], ["a\0", "", "🐼"])))
  do print(try json.encode(predicates(["é", "a\0"], ["é", "a"])))
  do print(try json.encode(predicates([true, false], [false])))
  do print(try json.encode(predicates([On, On], [Off])))
  do print(try json.encode(predicates([key_set(1), key_set(1)], [key_set(1)])))
  do print(subset?[String]([], []))
  do print(disjoint?[Int]([], []))
  do print(disjoint_keys?(1))
"#,
    );
    let mut inputs = vec![];
    for length in 0..=2 {
        for mut seed in 0..3usize.pow(length) {
            let mut rows = vec![];
            for _ in 0..length {
                rows.push([i64::MIN, 0, i64::MAX][seed % 3]);
                seed /= 3;
            }
            inputs.push(rows);
        }
    }
    // The first three keys collide in the final slot of a 16-slot index.
    inputs.push(vec![49, 61, 66, 0, 61, 49]);
    inputs.push(vec![49, 0, 61]);
    inputs.push(vec![66, 66, 66]);
    inputs.push((0..200).map(|i| i * 37 % 67).collect());
    let distinct = |values: Vec<i64>| {
        let mut output = vec![];
        for item in values {
            if !output.contains(&item) {
                output.push(item);
            }
        }
        output
    };
    let mut pairs = vec![];
    let mut expected = String::new();
    for left in &inputs {
        for right in &inputs {
            pairs.push([left, right]);
            let all = distinct([left.as_slice(), right.as_slice()].concat());
            let (common, rest): (Vec<_>, Vec<_>) = distinct(left.clone())
                .into_iter()
                .partition(|item| right.contains(item));
            let exclusive: Vec<_> = all.iter().filter(|key| !common.contains(key)).collect();
            writeln!(
                expected,
                "{}",
                serde_json::json!([all, common, rest, exclusive])
            )
            .unwrap();
            let subset = left.iter().all(|item| right.contains(item));
            let disjoint = !left.iter().any(|item| right.contains(item));
            writeln!(expected, "[{subset},{disjoint}]").unwrap();
        }
    }
    expected.push_str(
        r#"[["🐼","","a\u0000","é","é"],["🐼","é"],["","a\u0000"],["","a\u0000","é"]]
[[true,false],[false],[true],[true]]
["a"]
[]
true
true
[true,false]
[false,true]
[false,false]
[false,true]
[true,false]
true
true
false
"#,
    );
    program.verify(&serde_json::to_vec(&pairs).unwrap(), &expected, None);
}

#[test]
fn set_operations_keep_snapshots_and_charge_storage_once_per_distinct_key() {
    let source = r#"use std.collections

fn main()
  fails InputError, Bounds
  uses Console

  let key = try do read_stdin()
  mut left = Array(4096, key)
  left.append!("other")
  let right = Array(4096, key)
  mut both = collections.union(left, right)
  let common = collections.intersection(left, right)
  let rest = collections.difference(left, right)
  let exclusive = collections.symmetric_difference(left, right)
  try both.set!(0, "changed")
  do print(try left.first().require(Bounds))
  try left.set!(0, "left")
  do print(try common.first().require(Bounds))
  do print(try rest.first().require(Bounds))
  do print(try exclusive.first().require(Bounds))
  do print(both.length())
  do print(common.length())
  do print(rest.length())
  do print(exclusive.length())
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "sets.panda", last_use)
            .unwrap()
            .execute_with_input("🐼".as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, "🐼\n🐼\nother\nother\n2\n1\n1\n1\n".as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        let sites = report["sites"].as_array().unwrap();
        for (name, blocks, writes) in [
            ("union", 3, 6),
            ("intersection", 4, 5),
            ("difference", 4, 7),
            ("symmetric_difference", 4, 8),
        ] {
            let site = sites.iter().find(|site| site["operation"] == name).unwrap();
            assert_eq!(
                site["location"]["startByte"],
                source.find(&format!("collections.{name}")).unwrap()
            );
            assert_eq!(site["executions"], 1);
            assert_eq!(site["copiedBytes"], 0);
            assert_eq!(
                site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap(),
                blocks
            );
            assert_eq!(site["inPlaceWrites"], writes);
        }
        for site in sites.iter().filter(|site| site["operation"] == "set!") {
            assert_eq!(site["copiedBytes"], 0);
        }
    }
}

#[test]
fn symmetric_difference_reuses_disjoint_keys_and_allocates_one_filtered_array() {
    let source = r#"use std.collections
use std.json

fn main()
  fails Bounds, json.EncodeError
  uses Console

  let left = ["z", "b", "a", "a"]
  mut right = ["e", "g", "d", "c", "e"]
  let separate = collections.symmetric_difference(left, right)
  right.append!("b")
  let overlap = collections.symmetric_difference(left, right)
  mut one = ["solo"]
  let single = collections.symmetric_difference[String]([], one)
  try one.set!(0, "changed")
  do print(try json.encode(separate))
  do print(try json.encode(overlap))
  do print(try json.encode(single))
"#;
    let expected = r#"["z","b","a","e","g","d","c"]
["z","a","e","g","d","c"]
["solo"]
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "sets.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        let sites = report["sites"].as_array().unwrap();
        let calls = source.match_indices("collections.symmetric_difference");
        // Seven map rows. The overlap marks one row and emits six keys.
        for ((offset, _), (blocks, writes)) in calls.zip([(3, 21), (4, 28), (0, 0)]) {
            let site = sites
                .iter()
                .find(|s| s["location"]["startByte"] == offset)
                .unwrap();
            assert_eq!(site["operation"], "symmetric_difference");
            assert_eq!(site["executions"], 1);
            assert_eq!(site["copiedBytes"], 0);
            assert_eq!(
                site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap(),
                blocks
            );
            assert_eq!(site["inPlaceWrites"], writes);
        }
    }
}

#[test]
fn set_predicates_only_allocate_the_index_and_skip_it_for_empty_inputs() {
    let source = r#"use std.collections

fn main()
  uses Console

  let short = [7, 7]
  let long = [7, 8, 9, 10, 11, 12]
  let empty: Array[Int] = []
  do print(collections.subset?(long, short))
  do print(collections.disjoint?(short, long))
  do print(collections.disjoint?(long, short))
  do print(collections.subset?(empty, long))
  do print(collections.subset?(long, empty))
  do print(collections.disjoint?(long, empty))
  do print(collections.disjoint?(empty, long))
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "predicates.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"false\nfalse\nfalse\ntrue\nfalse\ntrue\ntrue\n");
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        let sites = report["sites"].as_array().unwrap();
        for (offset, _) in source.match_indices("collections.") {
            let site = sites
                .iter()
                .find(|s| s["location"]["startByte"] == offset)
                .unwrap();
            let call = source[offset..].lines().next().unwrap();
            let indexed = !call.contains("empty");
            assert!(matches!(
                site["operation"].as_str(),
                Some("subset?" | "disjoint?")
            ));
            assert_eq!(site["executions"], 1);
            assert_eq!(site["copiedBytes"], 0);
            // One distinct key in the shorter input, with three map columns.
            assert_eq!(
                site["allocations"].as_u64().unwrap() + site["poolHits"].as_u64().unwrap(),
                if indexed { 3 } else { 0 },
                "{call}"
            );
            assert_eq!(site["inPlaceWrites"], if indexed { 3 } else { 0 }, "{call}");
        }
    }
}

#[test]
fn search_bounds_match_linear_counts_and_custom_orderings_on_all_hosts() {
    let program = Program::new(
        r#"use std.collections
  Ordered
  lower_bound
  upper_bound
use std.json

type Entry
  rank: Int
  name: String

extend type Entry as Ordered
  fn before?(left: Entry, right: Entry)
    left.rank > right.rank

fn positions[T: Ordered](items: Array[T], value: T)
  uses Console

  do print(lower_bound(items, value))
  do print(upper_bound(items, value))

fn main()
  fails InputError, json.DecodeError
  uses Console

  let batches = try json.decode[Array[Array[Int]]](try do read_stdin())
  for items in batches
    for value in [Int.min, -2, -1, 0, 1, 2, Int.max]
      do positions(items, value)
  do print(lower_bound[Int]([], 7))
  do print(upper_bound[Int]([], 7))
  do positions([0d, 1d, 1.00d, 4d], 1.0d)
  do positions(["", "a", "a\0", "é", "é", "é", "🐼"], "é")
  let rows = [Entry(rank: 9, name: "a"), Entry(rank: 3, name: "b"), Entry(rank: 3, name: "c"), Entry(rank: 1, name: "d")]
  do positions(rows, Entry(rank: 3, name: "other"))
  do positions(rows, Entry(rank: 7, name: "missing"))
"#,
    );
    // Enumerate sorted arrays with zero, one or two of each key.
    let mut cases = vec![];
    for mut seed in 0..3usize.pow(4) {
        let mut items = vec![];
        for key in [i64::MIN, -1, 1, i64::MAX] {
            items.extend(std::iter::repeat_n(key, seed % 3));
            seed /= 3;
        }
        cases.push(items);
    }
    cases.push(vec![0; 4096]);
    cases.push((-1024..=1024).collect());
    let mut expected = String::new();
    for items in &cases {
        for value in [i64::MIN, -2, -1, 0, 1, 2, i64::MAX] {
            let lower = items.iter().filter(|&&item| item < value).count();
            let upper = items.iter().filter(|&&item| item <= value).count();
            writeln!(expected, "{lower}\n{upper}").unwrap();
        }
    }
    expected.push_str("0\n0\n1\n3\n4\n6\n1\n3\n1\n1\n");
    program.verify(&serde_json::to_vec(&cases).unwrap(), &expected, None);
}

#[test]
fn search_bounds_check_argument_labels_and_require_an_ordered_element_type() {
    for op in ["lower_bound", "upper_bound"] {
        let call = format!("collections.{op}");
        for (args, code, at) in [
            ("([1])", Code::ARITY, op),
            ("([1], other_value: 1)", Code::LABEL, "other_value"),
            ("([1], true)", Code::TYPE, "true"),
            ("([true], true)", Code::TYPE, "["),
            ("[Float]([1.5], 1.5)", Code::TYPE, call.as_str()),
            ("(items.view(), 1)", Code::TYPE, "items.view"),
            ("[Int, Int]([1], 1)", Code::ARITY, call.as_str()),
        ] {
            let source = format!(
                "use std.collections\nfn main()\n  let items = [1]\n  discard {call}{args}"
            );
            let error = check(&source).unwrap_err();
            assert_eq!(error.code, code, "{op}{args}: {error:?}");
            assert_eq!(&source[error.span.start..error.span.end], at, "{op}{args}");
        }
        let source = format!(
            "use std.collections\nfn bad[T](items: Array[T], value: T) -> Int\n  collections.{op}(items, value)"
        );
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, Code::TYPE);
        assert!(error.message.contains("std.collections.Ordered"));
        assert_eq!(&source[error.span.start..error.span.end], "items");
    }
    let source =
        "use std.collections\nfn main()\n  discard collections.insertion_index([1], 1, false)";
    assert_eq!(check(source).unwrap_err().code, Code::IMPORT);
}

#[test]
fn search_bounds_only_charge_the_comparator_and_use_logarithmic_comparisons() {
    let source = r#"use std.collections

type Entry
  rank: Int

extend type Entry as collections.Ordered
  fn before?(left: Entry, right: Entry)
    let scratch = Array(1, left.rank)
    scratch.length() == 1 and left.rank < right.rank

fn probe[T: collections.Ordered](items: Array[T], value: T)
  forbids HeapAlloc

  discard collections.lower_bound(items, value)
  discard collections.upper_bound(items, value)

fn main()
  uses Console

  probe([1, 2], 1)
  probe([1d, 2d], 1d)
  probe(["a", "b"], "a")
  let value = Entry(rank: 1)
  let rows = Array(4096, value)
  do print(collections.lower_bound(rows, value))
  do print(collections.upper_bound(rows, value))
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "bounds.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"0\n4096\n");
        assert_eq!(report["memory"]["liveBlocks"], 0);
        let sites = report["sites"].as_array().unwrap();
        let scratch = sites
            .iter()
            .find(|site| {
                site["location"]["startByte"] == source.find("Array(1, left.rank)").unwrap()
            })
            .unwrap();
        let comparisons = scratch["executions"].as_u64().unwrap();
        // Each search halves 4096 candidates at most 13 times.
        assert!((1..=26).contains(&comparisons), "{comparisons}");
    }
    for op in ["lower_bound", "upper_bound"] {
        let restricted = format!(
            "{source}\nfn restricted(rows: Array[Entry], value: Entry) -> Int\n  forbids HeapAlloc\n\n  collections.{op}(rows, value)"
        );
        let error = check(&restricted).unwrap_err();
        assert_eq!(error.code, Code::ALLOCATION);
        assert_eq!(&restricted[error.span.start..error.span.end], "Array");
        assert_eq!(
            error.json("bounds.panda")["callPath"],
            serde_json::json!([
                "restricted",
                format!("std.collections.{op}"),
                "Entry as std.collections.Ordered.before?"
            ])
        );
    }
}

#[test]
fn ordered_indices_and_stable_merge_keep_the_first_tied_record_on_all_hosts() {
    let source = r#"use std.collections
  Ordered
  min_index
  max_index
  merge_sorted
use std.json

type Entry
  rank: Int
  label: String

extend type Entry as Ordered
  fn before?(left: Entry, right: Entry)
    left.rank > right.rank

fn indices[T: Ordered](items: Array[T])
  uses Console

  do print(min_index(items).value_or(-1))
  do print(max_index(items).value_or(-1))

fn main()
  fails Bounds, json.EncodeError
  uses Console

  do indices[Int]([])
  do indices([7])
  do indices([0, Int.max, Int.min, Int.min, Int.max])
  do indices([1.5d, 1d, 1.00d])
  do indices(["🐼", "é", "é", "é"])
  let left = [Entry(rank: 3, label: "a"), Entry(rank: 3, label: "b"), Entry(rank: 0, label: "c")]
  let right = [Entry(rank: 4, label: "d"), Entry(rank: 3, label: "e"), Entry(rank: 0, label: "f")]
  mut rows = merge_sorted(left, right)
  do indices(rows)
  for item in rows
    do print(item.label)
  try rows.set!(0, Entry(rank: 0, label: "changed"))
  do print((try right.first().require(Bounds)).label)
  let values = [1, 2, 3]
  do print(try json.encode(merge_sorted(values, values)))
  do print(try json.encode(merge_sorted[Int]([], values)))
  do print(try json.encode(merge_sorted(values, [])))
  do print(try json.encode(merge_sorted[String]([], [])))
  do print(try json.encode(merge_sorted(["a", "é"], ["a\0", "🐼"])))
"#;
    let expected = concat!(
        "-1\n-1\n0\n0\n2\n1\n1\n0\n2\n0\n0\n4\n",
        "d\na\nb\ne\nc\nf\nd\n",
        "[1,1,2,2,3,3]\n[1,2,3]\n[1,2,3]\n[]\n",
        r#"["a","a\u0000","é","🐼"]"#,
        "\n"
    );
    Program::new(source).verify(b"", expected, None);
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "merge.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn ordered_indices_and_merge_use_linear_comparisons_and_only_one_output_array() {
    let source = r#"use std.collections

type Key
  rank: Int

extend type Key as collections.Ordered
  fn before?(left: Key, right: Key)
    let scratch = Array(1, left.rank)
    scratch.length() == 1 and left.rank < right.rank

fn scan[T: collections.Ordered](items: Array[T])
  forbids HeapAlloc

  discard collections.min_index(items)
  discard collections.max_index(items)

fn main()
  scan([4, 5])
  scan(["a", "b"])
  scan([2d, 3d])
  let a = [Key(rank: 0), Key(rank: 2), Key(rank: 4)]
  let b = [Key(rank: 1), Key(rank: 3), Key(rank: 5)]
  let rows = collections.merge_sorted(a, b)
  discard collections.min_index(rows)
  discard collections.max_index(rows)
  discard collections.merge_sorted(a, [])
  discard collections.merge_sorted[Key]([], b)
"#;
    for last_use in [true, false] {
        let report = trace(source, "merge.panda", last_use)
            .unwrap()
            .execute(std::io::sink())
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
        let sites = report["sites"].as_array().unwrap();
        let scratch = sites
            .iter()
            .find(|site| {
                site["location"]["startByte"] == source.find("Array(1, left.rank)").unwrap()
            })
            .unwrap();
        // Five for the interleaved merge and five per extremum.
        assert_eq!(scratch["executions"], 15);
        for (i, (offset, _)) in source.match_indices("collections.merge_sorted").enumerate() {
            let op = sites
                .iter()
                .find(|s| s["location"]["startByte"] == offset)
                .unwrap();
            assert_eq!(op["operation"], "merge_sorted");
            assert_eq!(op["copiedBytes"], 0);
            let blocks = op["allocations"].as_u64().unwrap() + op["poolHits"].as_u64().unwrap();
            assert_eq!(blocks, u64::from(i == 0));
        }
    }
    for name in ["min_index", "max_index"] {
        let restricted = format!(
            "{source}\nfn restricted(rows: Array[Key])\n  forbids HeapAlloc\n  discard collections.{name}(rows)"
        );
        let error = check(&restricted).unwrap_err();
        assert_eq!(error.code, Code::ALLOCATION);
        assert_eq!(&restricted[error.span.start..error.span.end], "Array");
        assert_eq!(
            error.json("index.panda")["callPath"],
            serde_json::json!([
                "restricted",
                format!("std.collections.{name}"),
                "Key as std.collections.Ordered.before?"
            ])
        );
    }
}

#[test]
fn ordered_indices_and_merge_require_ordered_elements() {
    for call in [
        "min_index([true])",
        "max_index([true])",
        "merge_sorted([true], [false])",
    ] {
        let input = format!("use std.collections\nfn main()\n  discard collections.{call}");
        let error = check(&input).unwrap_err();
        assert_eq!(error.code, Code::TYPE);
        assert!(
            error.message.contains("std.collections.Ordered"),
            "{error:?}"
        );
    }
    let private = "use std.collections\nfn main()\n  discard collections.extreme_index([1], false)";
    assert_eq!(check(private).unwrap_err().code, Code::IMPORT);
}
