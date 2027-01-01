//! The proof may traverse SDK bodies whose spans are synthetic link anchors.
use panda_lang::{Code, check};
use serde_json::{Value, json};

fn forbidden(source: &str, primary: &str, operation: &str, path: &[&str]) -> Value {
    let error = check(source).unwrap_err();
    let report = error.json("cost.panda");
    assert_eq!(error.code, Code::ALLOCATION, "{report}");
    let start = source.rfind(primary).unwrap();
    assert_eq!(error.span.start, start, "{report}");
    assert_eq!(error.span.end, start + primary.len(), "{report}");
    assert_eq!(report["restriction"], "HeapAlloc");
    assert_eq!(report["operation"], operation);
    assert_eq!(report["callPath"], json!(path));
    let note = &report["related"][0];
    assert_eq!(note["message"], "allocation guarantee declared here");
    assert_eq!(
        note["location"]["startByte"],
        source.find("HeapAlloc").unwrap()
    );
    assert!(!report.to_string().contains("$std."), "{report}");
    report
}

#[test]
fn collection_allocations_point_to_the_restricted_call_and_public_name() {
    let declarations = r#"use std.collections

fn earlier(mut _ old: Array[Int], mut _ table: Map[Int, Int])
  old.append!(1)
  table.set!(1, 2)
  discard collections.sorted(old)

fn restricted(mut _ items: Array[Int], mut _ data: Map[Int, Int])
  fails Bounds
  forbids HeapAlloc

"#;
    for (call, primary, operation, public) in [
        (
            "items.append!(2)",
            "items.append!",
            "array growth or copy-on-write",
            "Array.append!",
        ),
        (
            "items.append_all!(items)",
            "items.append_all!",
            "array growth or copy-on-write",
            "Array.append_all!",
        ),
        (
            "discard items.pop!()",
            "items.pop!",
            "array copy-on-write",
            "Array.pop!",
        ),
        (
            "try items.truncate!(1)",
            "items.truncate!",
            "array copy-on-write",
            "Array.truncate!",
        ),
        (
            "items.clear!()",
            "items.clear!",
            "array copy-on-write",
            "Array.clear!",
        ),
        (
            "discard try items.remove!(0)",
            "items.remove!",
            "array copy-on-write",
            "Array.remove!",
        ),
        (
            "try items.insert!(0, 2)",
            "items.insert!",
            "array copy-on-write",
            "Array.insert!",
        ),
        (
            "discard try items.replace!(0, 2)",
            "items.replace!",
            "array copy-on-write",
            "Array.replace!",
        ),
        (
            "try items.swap!(0, 1)",
            "items.swap!",
            "array copy-on-write",
            "Array.swap!",
        ),
        (
            "items.reverse!()",
            "items.reverse!",
            "array copy-on-write",
            "Array.reverse!",
        ),
        (
            "items.rotate!(1)",
            "items.rotate!",
            "array copy-on-write",
            "Array.rotate!",
        ),
        (
            "discard try items.slice(from: 0, to: 1)",
            "items.slice",
            "collection construction",
            "Array.slice",
        ),
        (
            "discard items.reversed()",
            "items.reversed",
            "array literal",
            "Array.reversed",
        ),
        (
            "data.set!(1, 2)",
            "data.set!",
            "array copy-on-write",
            "Map.set!",
        ),
        (
            "discard data.replace!(1, 2)",
            "data.replace!",
            "array copy-on-write",
            "Map.replace!",
        ),
        (
            "discard data.get_or_insert!(1, 2)",
            "data.get_or_insert!",
            "array copy-on-write",
            "Map.get_or_insert!",
        ),
        (
            "data.merge!(data)",
            "data.merge!",
            "array copy-on-write",
            "Map.merge!",
        ),
        (
            "discard data.remove!(1)",
            "data.remove!",
            "array copy-on-write",
            "Map.remove!",
        ),
        (
            "data.clear!()",
            "data.clear!",
            "array copy-on-write",
            "Map.clear!",
        ),
        (
            "discard collections.sorted(items)",
            "collections.sorted",
            "collection construction",
            "std.collections.sorted",
        ),
        (
            "discard collections.merge_sorted(items, items)",
            "collections.merge_sorted",
            "collection construction",
            "std.collections.merge_sorted",
        ),
        (
            "discard collections.union(items, items)",
            "collections.union",
            "collection construction",
            "std.collections.union",
        ),
        (
            "discard collections.intersection(items, items)",
            "collections.intersection",
            "collection construction",
            "std.collections.intersection",
        ),
        (
            "discard collections.difference(items, items)",
            "collections.difference",
            "collection construction",
            "std.collections.difference",
        ),
        (
            "discard collections.symmetric_difference(items, items)",
            "collections.symmetric_difference",
            "array copy-on-write",
            "std.collections.symmetric_difference",
        ),
        (
            "discard collections.subset?(items, items)",
            "collections.subset?",
            "collection construction",
            "std.collections.subset?",
        ),
        (
            "discard collections.disjoint?(items, items)",
            "collections.disjoint?",
            "collection construction",
            "std.collections.disjoint?",
        ),
        (
            "discard collections.unique(items)",
            "collections.unique",
            "collection construction",
            "std.collections.unique",
        ),
        (
            "discard collections.unique?(items)",
            "collections.unique?",
            "collection construction",
            "std.collections.unique?",
        ),
        (
            "discard collections.duplicates(items)",
            "collections.duplicates",
            "collection construction",
            "std.collections.duplicates",
        ),
    ] {
        let report = forbidden(
            &format!("{declarations}  {call}\n"),
            primary,
            operation,
            &["restricted", public],
        );
        assert_eq!(report["related"].as_array().unwrap().len(), 1, "{report}");
    }
}

#[test]
fn user_helpers_keep_their_real_call_chain_through_specialization() {
    let source = r#"fn push[T](mut _ items: Array[T], _ value: T)
  items.append!(value)

fn work(mut _ values: Array[Int])
  push(mut values, 42)

fn restricted(mut _ values: Array[Int])
  forbids HeapAlloc

  work(mut values)
"#;
    let report = forbidden(
        source,
        "items.append!",
        "array growth or copy-on-write",
        &["restricted", "work", "push", "Array.append!"],
    );
    let notes = report["related"].as_array().unwrap();
    assert_eq!(notes.len(), 3);
    for (note, name) in notes[1..].iter().zip(["work", "push"]) {
        assert_eq!(note["message"], format!("call to {name}"));
        assert_eq!(note["location"]["startByte"], source.rfind(name).unwrap());
    }
}

#[test]
fn user_allocations_in_arguments_and_comparators_keep_their_locations() {
    forbidden(
        "use std.collections\nfn restricted()\n  forbids HeapAlloc\n  discard collections.sorted([2, 1])\n",
        "[",
        "array literal",
        &["restricted"],
    );
    let source = r#"use std.collections

type Entry
  rank: Int

fn ordered?[T: collections.Ordered](_ left: T, _ right: T)
  forbids HeapAlloc

  T.before?(left, right)

extend type Entry as collections.Ordered
  fn before?(_ left: Entry, _ right: Entry)
    let data = [left.rank]
    left.rank < right.rank

fn main()
  discard ordered?(Entry(rank: 2), Entry(rank: 3))
"#;
    let report = forbidden(
        source,
        "[",
        "array literal",
        &["ordered?", "Entry as std.collections.Ordered.before?"],
    );
    assert_eq!(
        report["related"][1]["location"]["startByte"],
        source.find("T.before?").unwrap()
    );
}

#[test]
fn generated_codec_costs_use_the_call_instead_of_the_import() {
    let source = "use std.json\nfn restricted(_ s: String)\n  fails json.DecodeError\n  forbids HeapAlloc\n  discard try json.decode[Int](s)";
    forbidden(
        source,
        "json.decode",
        "JSON codec workspace",
        &["restricted", "std.json.decode"],
    );
    let source = r#"use std.json

fn show[T: json.Encodable](_ input: T) -> String
  fails json.EncodeError
  forbids HeapAlloc

  try input.encode()

fn main()
  fails json.EncodeError

  discard try show([true, false])
"#;
    forbidden(
        source,
        "input.encode",
        "collection construction",
        &["show", "std.json.Encodable.encode"],
    );
    forbidden(
        &source.replace("[true, false]", "42"),
        "input.encode",
        "JSON codec workspace",
        &["show", "Int as std.json.Encodable.encode"],
    );
}

#[test]
fn sdk_calls_in_other_files_stay_behind_unpublished_guarantees() {
    use panda_lang::project::{Lock, create, diagnostics};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let app = temp.path().join("demo");
    create(&app, false).unwrap();
    let main = r#"use std.collections

fn unrelated(_ items: Array[Int]) -> Array[Int] => collections.sorted(items)

fn restricted(_ items: Array[Int]) -> Array[Int]
  forbids HeapAlloc

  gather(items)

fn main() => ()
"#;
    let helper = "use std.collections.unique\n\nfn gather(_ items: Array[Int]) -> Array[Int] => unique(items)\n";
    fs::write(app.join("src/main.panda"), main).unwrap();
    let path = app.join("src/worker.panda");
    fs::write(&path, helper).unwrap();
    let report = || {
        let mut errors = diagnostics(&app, Lock::Locked).unwrap();
        assert_eq!(errors.len(), 1, "{errors:?}");
        errors.pop().unwrap().diagnostic
    };
    let issue = report();
    assert_eq!(issue["code"], "E0806", "{issue}");
    assert_eq!(
        issue["primary"]["startByte"],
        helper.rfind("unique").unwrap()
    );
    assert!(
        issue["primary"]["file"]
            .as_str()
            .unwrap()
            .ends_with("worker.panda")
    );
    assert_eq!(
        issue["callPath"],
        json!(["demo.restricted", "demo.gather", "std.collections.unique"])
    );
    assert_eq!(
        issue["related"][1]["location"]["startByte"],
        main.find("gather").unwrap()
    );

    fs::write(path, helper.replace("fn gather", "pub fn gather")).unwrap();
    let issue = report();
    assert_eq!(issue["code"], "E0807", "{issue}");
    assert_eq!(issue["primary"]["startByte"], main.find("gather").unwrap());
    assert_eq!(issue["callPath"], json!(["demo.restricted", "demo.gather"]));
    assert_eq!(issue["related"][1]["message"], "no published guarantee");
}
