use super::*;

#[test]
fn constructor_labels_do_not_suggest_private_defaulted_fields() {
    let (_temp, p) = program(&[
        (
            "model",
            "pub type Badge\n  pub init\n  secret: Int = 7\n  pub id: Int\n",
        ),
        (
            "main",
            "use demo.model.Badge\nfn main()\n  discard Badge(1)\n",
        ),
    ]);
    let report = json_output(p.directory(), &["check", "--json"], 1);
    let issue = &report["diagnostics"][0];
    assert_eq!(issue["code"], "E0307", "{report}");
    assert_eq!(issue["expected"], "id");
    assert!(!issue.to_string().contains("secret"), "{issue}");
}

#[test]
fn a_redundant_predicate_result_has_one_review_only_deletion() {
    let main = "use demo.validate.accept?\nfn main()\n  uses Console\n\n  do print(accept?(2))\n";
    for (header, annotation, body) in [
        (
            "pub fn accept?(值: Int)",
            " -> Bool",
            "  # keep\r\n  值 > 0\r\n",
        ),
        (
            "pub fn accept?(\n  值: Int,\n)",
            "  ->  Bool",
            " => 值 > 0\n",
        ),
        ("pub fn accept?(值: Int)", "->Bool", "=> 值 > 0\n"),
    ] {
        let source = format!("{header}{annotation}{body}");
        let (_temp, p) = program(&[("main", main), ("validate", &source)]);
        let file = module_path(p.directory(), "validate");
        let report = json_output(p.directory(), &["check", "--json"], 1);
        let issue = &report["diagnostics"][0];
        assert_eq!(issue["code"], "E0100", "{report}");
        assert_eq!(issue["primary"]["startByte"], source.find("->").unwrap());
        assert_eq!(
            issue["suggestions"],
            json!([{
                "applicability": "review",
                "edits": [{
                    "file": issue["primary"]["file"],
                    "startByte": header.len(),
                    "endByte": header.len() + annotation.len(),
                    "text": ""
                }]
            }])
        );
        json_output(p.directory(), &["fix", "--json"], 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        let edit = &issue["suggestions"][0]["edits"][0];
        let mut corrected = source;
        corrected.replace_range(
            edit["startByte"].as_u64().unwrap() as usize
                ..edit["endByte"].as_u64().unwrap() as usize,
            edit["text"].as_str().unwrap(),
        );
        assert_eq!(corrected, format!("{header}{body}"));
        fs::write(file, corrected).unwrap();
        json_output(p.directory(), &["check", "--json"], 0);
        assert_eq!(panda(p.directory(), &["run"], 0).stdout, b"true\n");
    }
}

#[test]
fn conflicting_or_incomplete_predicate_results_do_not_offer_edits() {
    let temp = Temp::new();
    let file = temp.0.join("example.panda");
    for result in [
        "Int",
        "Boolean",
        "Bool[Other]",
        "Bool.foo",
        "Bool, Other",
        "",
        "# keep\n  Bool",
    ] {
        let source = format!("fn accept?(n: Int) -> {result}\n  n > 0\n");
        fs::write(&file, source).unwrap();
        let report = json_output(&temp.0, &["check", "example.panda", "--json"], 1);
        let issue = &report["diagnostics"][0];
        assert_eq!(issue["code"], "E0100", "{report}");
        assert!(issue.get("suggestions").is_none(), "{issue}");
    }
}

#[test]
fn the_first_report_supplies_both_import_paths_and_all_call_labels() {
    let temp = Temp::new();
    let file = temp.0.join("example.panda");
    let source = r#"use std.math

fn main()
  uses Console

  match math.clamp(3, 1, 2)
    Ok(value) -> do print(value)
    Err(_) -> do print("invalid bounds")
  match path.join("one", "two")
    Ok(value) -> do print(value)
    Err(_) -> do print("invalid path")
  match split("one,two", by: ",")
    Ok(parts) -> do print(parts.length())
    Err(_) -> do print("invalid separator")
"#;
    fs::write(&file, source).unwrap();
    let args = ["check", "--json", "example.panda"];
    let report = json_output(&temp.0, &args, 1);
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 3, "{report}");
    let clamp = &errors[0];
    assert_eq!(clamp["code"], "E0307");
    assert_eq!(clamp["callee"], "std.math.clamp");
    assert_eq!(clamp["expected"], "min");
    let signature = clamp["callSignature"].as_str().unwrap();
    assert!(signature.contains("min: Int, max: Int) -> Int fails Bounds"));
    let mut repaired = String::new();
    for (error, name) in errors[1..].iter().zip(["std.path.join", "std.text.split"]) {
        assert_eq!(error["code"], "E0201");
        let import = &error["importCandidate"];
        assert_eq!(import["name"], name);
        assert!(import["signature"].as_str().unwrap().contains(" fails "));
        repaired += &format!("use {}\n", import["path"].as_str().unwrap());
    }
    assert!(errors.iter().all(|e| e.get("suggestions").is_none()));
    let text = String::from_utf8(panda(&temp.0, &["check", "example.panda"], 1).stderr).unwrap();
    for hint in [signature, "use std.path", "use std.text.split"] {
        assert!(text.contains(hint), "{text}");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    repaired += &source.replace("clamp(3, 1, 2)", "clamp(3, min: 1, max: 2)");
    fs::write(&file, repaired).unwrap();
    json_output(&temp.0, &args, 0);
    assert_eq!(
        panda(&temp.0, &["run", "example.panda"], 0).stdout,
        b"2\none/two\n2\n"
    );
}

#[test]
fn nested_call_errors_preserve_the_resolved_callee_and_authority_boundary() {
    let main = r#"use demo.pricing.quote
use std.text
use std.fs

fn main()
  discard quote("one", 5)
  discard quote(text.trim(42), digits: 2)
  discard quote("one")
  discard try quote("one", digits: 2)
  discard try text.trim("one")
  discard fs.read("file")
  discard do fs.read("file")
  discard do text.trim("one")
  discard try text.split("one,two", by: ",")
  discard try 1
"#;
    let pricing = "pub fn quote(units: String, *, digits: Int) -> String => units\n";
    let (_temp, p) = program(&[("main", main), ("pricing", pricing)]);
    let report = json_output(p.directory(), &["check", "--json"], 1);
    let errors = report["diagnostics"].as_array().unwrap();
    let expected = [
        ("E0307", "demo.pricing.quote"),
        ("E0301", "std.text.trim"),
        ("E0302", "demo.pricing.quote"),
        ("E0602", "demo.pricing.quote"),
        ("E0602", "std.text.trim"),
        ("E0502", "std.fs.read"),
        ("E0501", "std.fs.read"),
        ("E0503", "std.text.trim"),
        ("E0602", "std.text.split"),
    ];
    assert_eq!(errors.len(), expected.len() + 1, "{report}");
    for (error, (code, callee)) in errors.iter().zip(expected) {
        assert_eq!(error["code"], code, "{error}");
        assert_eq!(error["callee"], callee, "{error}");
        assert!(error["callSignature"].is_string(), "{error}");
    }
    let location = &errors[0]["related"][0]["location"];
    assert!(
        location["file"]
            .as_str()
            .unwrap()
            .ends_with("pricing.panda")
    );
    assert_eq!(location["startByte"], pricing.find("digits").unwrap());
    assert_eq!(
        errors[0]["callSignature"],
        "fn demo.pricing.quote(units: String, *, digits: Int) -> String"
    );
    assert!(errors[1].get("related").is_none());
    assert_eq!(errors[2]["expected"], 2);
    assert_eq!(errors[2]["actual"], 1);
    for error in &errors[5..7] {
        assert_eq!(error["missingEffects"], json!(["FileSystem.Read"]));
        assert_eq!(error["callerEffects"], json!([]));
        assert!(
            error["callSignature"]
                .as_str()
                .unwrap()
                .contains("fails std.fs.FileError uses FileSystem.Read")
        );
    }
    assert_eq!(errors[5]["suggestions"][0]["edits"][0]["text"], "do ");
    assert!(errors[6].get("suggestions").is_none());
    assert_eq!(errors[8]["missingFailures"], json!(["std.text.TextError"]));
    assert!(errors[8].get("suggestions").is_none());
    assert!(errors[9].get("callee").is_none());
    assert_eq!(
        fs::read_to_string(p.directory().join("src/main.panda")).unwrap(),
        main
    );
}

#[test]
fn overlapping_error_arms_locate_the_conflict_and_list_unambiguous_alternatives() {
    let temp = Temp::new();
    let file = temp.0.join("match.panda");
    let args = ["check", "--json", "match.panda"];
    let source = r#"use std.json

fn add() -> Int
  fails json.DecodeError, Overflow, Bounds

  fail Bounds

fn label() -> Int
  match add()
    Ok(value) -> value
    Err(json.DecodeError) -> 0
    Err(Overflow) -> 1
    Err(_) -> 2

fn main()
  uses Console

  do print(label())
"#;
    for pattern in ["Err(_)", "Err(error)"] {
        let input = source.replace("Err(_)", pattern);
        fs::write(&file, &input).unwrap();
        let report = json_output(&temp.0, &args, 1);
        let error = &report["diagnostics"][0];
        assert_eq!(error["code"], "E0301");
        assert_eq!(error["primary"]["startByte"], input.find(pattern).unwrap());
        assert_eq!(
            error["related"][0]["location"]["startByte"],
            input.find("Err(json").unwrap()
        );
        assert_eq!(
            error["failureTypes"],
            json!(["Overflow", "Bounds", "std.json.DecodeError"])
        );
        assert_eq!(error["remainingCases"], json!(["Err(Bounds)"]));
        assert!(error.get("suggestions").is_none());
        let corrected = input.replace(pattern, error["remainingCases"][0].as_str().unwrap());
        fs::write(&file, corrected).unwrap();
        json_output(&temp.0, &args, 0);
        assert_eq!(panda(&temp.0, &["run", "match.panda"], 0).stdout, b"2\n");
    }
    let early = source
        .replace("Err(json.DecodeError)", "Err(error)")
        .replace("Err(_)", "Err(json.DecodeError)");
    fs::write(&file, &early).unwrap();
    let report = json_output(&temp.0, &args, 1);
    let error = &report["diagnostics"][0];
    assert_eq!(
        error["primary"]["startByte"],
        early.find("Err(Overflow)").unwrap()
    );
    assert_eq!(
        error["related"][0]["location"]["startByte"],
        early.find("Err(error)").unwrap()
    );
    assert_eq!(error["remainingCases"], json!(["Err(Bounds)"]));

    for case in [
        "Err(Bounds)",
        "Err(Overflow)",
        "Err(unknown)",
        "Err(Unknown)",
    ] {
        fs::write(&file, source.replace("Err(json.DecodeError)", case)).unwrap();
        let report = json_output(&temp.0, &args, 1);
        assert!(report["diagnostics"][0].get("remainingCases").is_none());
    }
    let redundant = source.replace("    Err(_)", "    Err(Bounds) -> 3\n    Err(_)");
    fs::write(&file, redundant).unwrap();
    let report = json_output(&temp.0, &args, 1);
    assert_eq!(report["diagnostics"][0]["remainingCases"], json!([]));

    // A lowercase payload would introduce another binding instead of a case.
    fs::write(&file, "type Problem\n  Absent\n  other\nfn label(v: Result[Int, Problem]) -> Int\n  match v\n    Ok(n) -> n\n    Err(Absent) -> 0\n    Err(_) -> 1\n").unwrap();
    let report = json_output(&temp.0, &args, 1);
    assert_eq!(report["diagnostics"][0]["failureTypes"], json!(["Problem"]));
    assert!(report["diagnostics"][0].get("remainingCases").is_none());
}

#[test]
fn collection_diagnostics_include_byte_specializations_and_view_ranges() {
    let source = r#"fn main()
  let bytes = "a".bytes()
  discard bytes.get(offset: 0)
  let items = [1, 2]
  discard items.view(0, 1)
  discard try items.length()
  discard items.slice(from: 1, to: 2)
"#;
    let (_temp, p) = program(&[("main", source)]);
    let report = json_output(p.directory(), &["check", "--json"], 1);
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 4, "{report}");
    let signature = |i: usize| errors[i]["callSignature"].as_str().unwrap();
    assert!(signature(0).starts_with("View[Byte].get(index: Int) -> Option[Int]"));
    assert!(signature(1).contains("Array[T].view() -> View[T]"));
    assert!(signature(1).contains("Array[T].view(start..end) -> View[T] fails Bounds"));
    assert_eq!(errors[2]["callee"], "Array.length");
    assert_eq!(errors[2]["code"], "E0602");
    assert_eq!(errors[3]["callee"], "Array.slice");
    assert_eq!(errors[3]["code"], "E0601");
    assert_eq!(errors[3]["canPropagate"], false);
}

#[test]
fn unknown_calls_never_guess_among_modules_or_reinterpret_bound_receivers() {
    let temp = Temp::new();
    let file = temp.0.join("mistake.panda");
    let args = ["check", "--json", "mistake.panda"];
    fs::write(
        &file,
        r#"fn main()
  discard join("a", "b")
  let path = 1
  discard path.join("a", "b")
  discard fs.unknown(1)
  discard [1, 2].unknown()
  discard "é".length()
"#,
    )
    .unwrap();
    let report = json_output(&temp.0, &args, 1);
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 5, "{report}");
    for error in errors {
        assert_eq!(error["code"], "E0201");
        for field in ["callee", "callSignature", "importCandidate", "suggestions"] {
            assert!(error.get(field).is_none(), "{error}");
        }
    }
    assert_eq!(errors[3]["catalogFilter"], "Array");
    assert_eq!(errors[4]["catalogFilter"], "String");
    for unit in [
        "bytes().length()",
        "scalars().count()",
        "graphemes().count()",
    ] {
        assert!(errors[4]["message"].as_str().unwrap().contains(unit));
    }
    fs::write(&file, "use std.text\nfn main()\n  discard text.unkown(1)\n").unwrap();
    let report = json_output(&temp.0, &args, 1);
    assert_eq!(report["diagnostics"][0]["catalogFilter"], "std.text");
    fs::write(
        &file,
        "fn main()\n  fails path.PathError\n  discard try path.join(\"a\", \"b\")\n",
    )
    .unwrap();
    let report = json_output(&temp.0, &args, 1);
    assert_eq!(
        report["diagnostics"][0]["importCandidate"]["path"],
        "std.path"
    );
}

#[test]
fn one_report_restores_qualified_calls_hidden_behind_missing_standard_types() {
    let temp = Temp::new();
    let path = temp.0.join("bounds.panda");
    let program = include_str!("../../benchmarks/fuzz/bounds.panda");
    let (_, body) = program.split_once("\n\n").unwrap();
    let source = format!("# 🐼\r\n{}", body.replace('\n', "\r\n"));
    fs::write(&path, &source).unwrap();
    let report = json_output(&temp.0, &["check", "bounds.panda", "--json"], 1);
    let mut imports = std::collections::BTreeSet::new();
    for issue in report["diagnostics"].as_array().unwrap() {
        let name = issue["importCandidate"]["path"].as_str().unwrap();
        let at = &issue["primary"];
        let bytes =
            at["startByte"].as_u64().unwrap() as usize..at["endByte"].as_u64().unwrap() as usize;
        assert_eq!(at["file"], "bounds.panda");
        assert_eq!(source[bytes].split('.').next(), name.strip_prefix("std."));
        assert!(issue.get("suggestions").is_none());
        assert!(imports.insert(name));
    }
    let clauses: String = imports.iter().map(|name| format!("use {name}\n")).collect();
    assert_eq!(clauses.trim_end(), program.split_once("\n\n").unwrap().0);
    json_output(&temp.0, &["fix", "bounds.panda", "--json"], 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    fs::write(path, clauses + &source).unwrap();
    json_output(&temp.0, &["check", "bounds.panda", "--json"], 0);
}

#[test]
fn missing_module_reports_preserve_the_source_of_each_use() {
    let main = "fn main()\n  fails text.TextError\n\n  discard try text.parse_int(\"0\")\n";
    let helper =
        "pub fn number(s: String) -> Int\n  fails text.TextError\n\n  try text.parse_int(s)\n";
    let (_temp, project) = program(&[("main", main), ("helper", helper)]);
    let files = [
        project.directory().join("src").join("main.panda"),
        module_path(project.directory(), "helper"),
    ];
    let problems = project.diagnostics();
    assert_eq!(problems.len(), 2, "{problems:?}");
    for file in files {
        let issue = problems
            .iter()
            .map(|p| &p.diagnostic)
            .find(|d| {
                let reported = d["primary"]["file"].as_str().unwrap();
                same_file::is_same_file(reported, &file).unwrap()
            })
            .unwrap_or_else(|| panic!("no diagnostic for {}: {problems:?}", file.display()));
        assert_eq!(issue["importCandidate"]["path"], "std.text");
        assert_eq!(issue["code"], "E0204");
    }
    assert!(project.check(true).is_err());
    assert!(project.compile(false, true).is_err());
    let verified = json_output(project.directory(), &["verify", "--json"], 1);
    assert_eq!(verified["diagnostics"].as_array().unwrap().len(), 2);
}

#[test]
fn import_recovery_never_reports_speculative_body_errors_or_bound_receivers() {
    let main = r#"fn main()
  fails text.TextError

  let path = 1
  discard try text.parse_int("0")
  discard path.join("a", "b")
  discard join("a", "b")
  discard math.midpoint(1, 2)
  discard 1 + "bad"
"#;
    let (_temp, project) = program(&[("main", main)]);
    let errors = project.diagnostics();
    let candidates: Vec<_> = errors
        .iter()
        .map(|p| p.diagnostic["importCandidate"]["path"].as_str().unwrap())
        .collect();
    assert_eq!(candidates, ["std.text", "std.math"]);
}
