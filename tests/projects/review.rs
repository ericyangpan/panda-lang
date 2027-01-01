use super::*;

fn pair(before: &str, after: &str) -> (Temp, PathBuf) {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_dir_all(app.join("src/math")).unwrap();
    fs::write(app.join("src/main.panda"), before).unwrap();
    copy_sources(&app, &temp.0.join("old"));
    fs::write(app.join("src/main.panda"), after).unwrap();
    (temp, app)
}

fn review(app: &Path, status: &str) -> Value {
    let result = json_output(
        app,
        &["review", "../old", "--json"],
        i32::from(status != "passed"),
    );
    assert_eq!(result["status"], status, "{result}");
    result
}

#[test]
fn reviews_relocated_templates_without_touching_sources_or_executing_main() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let before = temp.0.join("old");
    copy_sources(&app, &before);
    let report = review(&app, "passed");
    assert_eq!(report["baseline"]["testCount"], 2);
    assert_eq!(report["current"]["failures"], json!([]));
    assert_eq!(report["replay"]["testCount"], 2);
    assert_eq!(report["testChanges"], json!([]));
    assert_eq!(report["dependencyChanges"], json!([]));
    assert_eq!(report["diff"]["checked"], true);
    let text = String::from_utf8(panda(&temp.0, &["review", "old", "--project", "demo"], 0).stdout)
        .unwrap();
    assert!(text.contains("baseline  check and lint passed, 2 tests passed"));
    assert!(text.contains("current  check and lint passed, 2 tests passed"));
    assert!(text.contains("baseline replay  2 tests, 0 failed"));
    assert!(!text.contains("144"));
    for name in ["Panda.lock", "Panda.toml", "src/main.panda"] {
        assert_eq!(
            fs::read(app.join(name)).unwrap(),
            fs::read(before.join(name)).unwrap()
        );
    }
}

#[test]
fn implementation_edits_and_new_tests_can_pass() {
    let source = "fn amount() -> Int\n  7\n\nfn test_amount()\n  assert(amount() == 7)\n";
    let after = source
        .replace("  7\n", "  let n = 7\n  n\n")
        .replace("  assert", "  # still seven\n  assert")
        + "\nfn test_more()\n  assert(amount() > 0)\n";
    let (_temp, app) = pair(source, &after);
    let r = review(&app, "passed");
    assert_eq!(r["current"]["testCount"], 2);
    assert_eq!(r["testChanges"].as_array().unwrap().len(), 1);
    assert_eq!(r["testChanges"][0]["kind"], "added");
    assert_eq!(r["replay"]["testCount"], 1);
}

#[test]
fn two_independently_green_trees_can_fail_the_original_expectation() {
    let src = "fn amount() -> Int\n  7\n\nfn test_amount()\n  assert(amount() == 7)\n";
    let (_temp, app) = pair(src, &src.replace('7', "8"));
    let r = review(&app, "failed");
    assert_eq!(r["baseline"]["ok"], true);
    assert_eq!(r["current"]["ok"], true);
    assert_eq!(r["diff"]["changes"], json!([]));
    assert_eq!(r["testChanges"][0]["kind"], "changed");
    let failure = &r["replay"]["failures"][0];
    assert_eq!(failure["status"], "assertionFailed");
    assert!(
        failure["failureLocation"]["file"]
            .as_str()
            .unwrap()
            .contains("old")
    );
    assert!(failure["expression"].as_str().unwrap().contains("== 7"));
}

#[test]
fn old_asserting_helpers_survive_edits_and_new_helpers_do_not_block() {
    let src = "fn value() -> Int\n  7\n\nfn expect(_ n: Int)\n  assert(n == 7)\n\nfn test_value()\n  expect(value())\n";
    let after = src.replace('7', "8") + "\nfn more()\n  assert(true)\n\nfn test_more()\n  more()\n";
    let (_temp, app) = pair(src, &after);
    let r = review(&app, "failed");
    assert_eq!(r["replay"]["failures"][0]["name"], "demo.test_value");
    assert!(
        r["testChanges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["subject"] == "helper"
                && c["name"] == "demo.expect"
                && c["kind"] == "changed")
    );
    assert_eq!(r["current"]["ok"], true);
}

#[test]
fn replays_removed_properties_with_counterexample_and_original_source() {
    let src = "fn accept?(_ n: Int)\n  n == 7\n\nfn test_rule(_ n: Int)\n  assert(accept?(n) == (n == 7))\n";
    let (_temp, app) = pair(src, "fn accept?(_ n: Int)\n  n >= 0\n");
    let r = review(&app, "failed");
    assert_eq!(r["testChanges"][0]["kind"], "removed");
    assert_eq!(r["current"]["stages"]["test"]["status"], "skipped");
    let f = &r["replay"]["failures"][0];
    assert_eq!(f["kind"], "property");
    assert!(f["counterexample"].is_array());
    assert!(f["replay"].as_str().unwrap().starts_with("demo.test_rule="));
}

#[test]
fn doc_examples_are_replayed_as_the_old_public_consumer() {
    let src =
        "## A sample.\n## ```panda\n## assert(value() == 7)\n## ```\npub fn value() -> Int\n  7\n";
    let (temp, app) = pair(src, &src.replace('7', "8"));
    let r = review(&app, "failed");
    assert_eq!(r["testChanges"][0]["subject"], "documentation");
    assert_eq!(r["replay"]["failures"][0]["kind"], "documentation");
    fs::write(
        temp.0.join("demo/src/main.panda"),
        src.replace("A sample.", "Another sample."),
    )
    .unwrap();
    assert_eq!(review(&app, "passed")["testChanges"], json!([]));
}

#[test]
fn missing_evidence_is_visible_and_never_green() {
    let src = "fn value() -> Int\n  7\n";
    let (_temp, app) = pair(src, src);
    let r = review(&app, "unverified");
    assert_eq!(r["replay"]["status"], "skipped");
    let (_temp, app) = pair(
        &(src.to_owned() + "\nfn test_value()\n  assert(value() == 7)\n"),
        "fn other() -> Int\n  8\n",
    );
    let r = review(&app, "unverified");
    assert_eq!(r["replay"]["status"], "blocked");
    assert_eq!(r["diagnostics"].as_array().unwrap().len(), 1);
}

#[test]
fn a_passing_replay_still_reports_a_changed_or_removed_test() {
    let src = "fn value() -> Int\n  7\n\nfn test_value()\n  assert(value() == 7)\n";
    for after in [
        src.replace("== 7", "> 0"),
        src.split("\nfn test").next().unwrap().to_owned(),
    ] {
        let (_temp, app) = pair(src, &after);
        let r = review(&app, "reviewRequired");
        assert_eq!(r["replay"]["status"], "passed");
        assert_eq!(r["testChanges"][0]["name"], "demo.test_value");
    }
}

#[test]
fn includes_private_entry_failure_and_host_changes_even_with_green_tests() {
    let src = "fn main()\n  uses Console\n\n  do print(1)\n\nfn test_ok()\n  assert(true)\n";
    let (_temp, app) = pair(
        src,
        &src.replace(
            "  uses Console\n\n  do print(1)",
            "  fails Bounds\n\n  fail Bounds",
        ),
    );
    let r = review(&app, "reviewRequired");
    assert_eq!(r["replay"]["status"], "passed");
    assert_eq!(
        r["entryContractChange"]["after"]["fails"],
        json!(["Bounds"])
    );
    assert!(r["diff"]["entryHostChange"].is_object());
}

#[test]
fn dependency_pins_are_distinct_from_public_signatures() {
    let src = "fn test_ok()\n  assert(true)\n";
    let (temp, app) = pair(src, src);
    let dep = temp.package("dep", true);
    edit_dependency(&app, "dep", Some(("../dep", "*"))).unwrap();
    let result = review(&app, "reviewRequired");
    assert_eq!(result["dependencyChanges"][0]["kind"], "added");
    let old = temp.0.join("old");
    edit_dependency(&old, "dep", Some(("../dep", "*"))).unwrap();
    assert_eq!(review(&app, "passed")["dependencyChanges"], json!([]));
    copy_sources(&dep, &temp.0.join("relocated"));
    let manifest = app.join("Panda.toml");
    let contents = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, contents.replace("../dep", "../relocated")).unwrap();
    Project::open(&app, Lock::Update).unwrap();
    assert_eq!(
        review(&app, "reviewRequired")["dependencyChanges"][0]["kind"],
        "changed"
    );
}

#[test]
fn a_failed_prerequisite_never_produces_a_partial_pass() {
    let valid = "fn test_value()\n  assert(true)\n";
    let (temp, app) = pair(valid, "fn test_value()\n  assert(unknown)\n");
    let r = review(&app, "failed");
    assert_eq!(r["replay"]["status"], "blocked");
    assert!(r.get("diff").is_none());
    assert_eq!(r["current"]["stages"]["check"]["status"], "failed");
    fs::write(app.join("src/main.panda"), valid).unwrap();
    fs::write(
        temp.0.join("old/src/main.panda"),
        valid.replace("true", "false"),
    )
    .unwrap();
    let r = review(&app, "failed");
    assert_eq!(r["baseline"]["failures"][0]["status"], "assertionFailed");
    assert_eq!(r["current"]["ok"], true);
    let missing = temp.0.join("old/Panda.lock");
    fs::remove_file(&missing).unwrap();
    assert!(
        !json_output(&app, &["review", "../old", "--json"], 1)["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!missing.exists());
    temp.package("another", false);
    json_output(&app, &["review", "../another", "--json"], 1);
    for args in [
        &["review"][..],
        &["review", "../old", "--effects"],
        &["review", "../old", "--dry-run"],
    ] {
        panda(&app, args, 2);
    }
}

#[test]
fn test_fixtures_retain_private_expectations_but_leave_the_implementation_current() {
    let src = "fn amount() -> Int => 7\n";
    for fixture in [
        "const expected = 7\n\nfn test_amount()\n  assert(amount() == expected)\n",
        "fn expected() -> Int => 7\n\nfn test_amount()\n  assert(amount() == expected())\n",
        "fn correct?(_ n: Int) => n == 7\n\nfn test_amount()\n  assert(correct?(amount()))\n",
        "const expected = 7\n\nfn correct?(_ n: Int) => n == expected\n\nfn test_amount()\n  assert(correct?(amount()))\n",
    ] {
        let (temp, app) = pair(src, &src.replace('7', "8"));
        fs::write(temp.0.join("old/src/value_test.panda"), fixture).unwrap();
        fs::write(app.join("src/value_test.panda"), fixture.replace('7', "8")).unwrap();
        let r = review(&app, "failed");
        assert_eq!(r["replay"]["status"], "failed", "{r}");
        assert_eq!(r["testChanges"][0]["subject"], "helper", "{r}");
        assert_eq!(r["testChanges"][0]["kind"], "changed", "{r}");
    }
}

#[test]
fn replay_resolves_an_old_import_with_current_visibility_and_library_bodies() {
    let src =
        "use std.collections\n\nfn test_ok()\n  assert(collections.lower_bound([1, 3], 2) == 1)\n";
    let (_temp, app) = pair(src, "fn something() -> Int => 42\n");
    let r = review(&app, "reviewRequired");
    assert_eq!(r["replay"]["status"], "passed");
    let (temp, app) = pair(
        "use billing.amount\n\nfn test_ok()\n  assert(amount() == 7)\n",
        "fn other() -> Int => 1\n",
    );
    for (project, access) in [(temp.0.join("old"), "pkg "), (app.clone(), "")] {
        fs::create_dir(project.join("src/billing")).unwrap();
        fs::write(
            project.join("src/billing/charge.panda"),
            format!("{access}fn amount() -> Int => 7\n"),
        )
        .unwrap();
    }
    let r = review(&app, "unverified");
    assert_eq!(r["replay"]["status"], "blocked");
    assert!(
        r["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("private"),
        "{r}"
    );
}

#[test]
fn documentation_replay_respects_current_public_visibility_and_ignores_comments() {
    let src = "## ```panda\n## assert(amount() == 7)\n## ```\npub fn amount() -> Int => 7\n";
    let (_temp, app) = pair(
        src,
        &src.replace("## assert", "## # check amount\n## assert"),
    );
    review(&app, "passed");
    let (_temp, app) = pair(src, "fn amount() -> Int => 7\n");
    assert_eq!(review(&app, "unverified")["replay"]["status"], "blocked");
}

#[test]
fn fewer_assertions_in_the_unchanged_old_suite_need_review() {
    let src = "fn cases() -> Array[Int] => [1, 2]\n\nfn test_cases()\n  for item in cases()\n    assert(item > 0)\n";
    let (_temp, app) = pair(src, &src.replace("[1, 2]", "[1]"));
    let r = review(&app, "reviewRequired");
    assert_eq!(r["reducedChecks"][0]["beforeAssertions"], 2);
    assert_eq!(r["reducedChecks"][0]["afterAssertions"], 1);
    assert_eq!(r["testChanges"], json!([]));
}

#[test]
fn inlining_a_private_implementation_does_not_lose_mixed_file_tests() {
    for (import, body) in [("legacy.cost", "cost()"), ("legacy", "legacy.cost()")] {
        let src = format!(
            "use {import}\n\nfn amount() -> Int => {body}\n\nfn test_amount() => assert(amount() == 7)\n"
        );
        let (temp, app) = pair(
            &src,
            "fn amount() -> Int => 7\n\nfn test_amount() => assert(amount() == 7)\n",
        );
        let old = temp.0.join("old/src/legacy");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("cost.panda"), "pkg fn cost() -> Int => 7\n").unwrap();
        review(&app, "passed");
    }
}

#[test]
fn changed_record_defaults_and_methods_in_test_files_are_reported() {
    let src = "fn amount() -> Int => 7\n";
    for fixture in [
        "type Expected\n  amount: Int = 7\n\nfn test_amount() => assert(amount() == Expected().amount)\n",
        "type Expected\n  amount: Int\n\nextend Expected\n  fn accepted?() => @amount == 7\n\nfn test_amount() => assert(Expected(amount: amount()).accepted?())\n",
    ] {
        let (temp, app) = pair(src, src);
        fs::write(temp.0.join("old/src/value_test.panda"), fixture).unwrap();
        fs::write(app.join("src/value_test.panda"), fixture).unwrap();
        review(&app, "passed");
        fs::write(app.join("src/main.panda"), src.replace('7', "8")).unwrap();
        fs::write(app.join("src/value_test.panda"), fixture.replace('7', "8")).unwrap();
        let r = review(&app, "reviewRequired");
        assert_eq!(r["testChanges"][0]["subject"], "fixture");
    }
}

#[test]
fn sdk_anchors_are_never_counted_as_test_definitions() {
    for (import, call) in [
        ("std.collections", "collections.lower_bound([1, 3], 2) == 1"),
        ("std.json", r#"json.decode[Int]("1").ok?()"#),
        ("std.text", r#"text.trim(" a ") == "a""#),
        ("std.math", "math.min(7, 9) == 7"),
    ] {
        let (temp, app) = pair("fn value() -> Int => 7\n", "fn value() -> Int => 7\n");
        let src = format!("use {import}\n\nfn test_ok() => assert({call})\n");
        let path = app.join("src/main_test.panda");
        fs::write(temp.0.join("old/src/main_test.panda"), &src).unwrap();
        fs::write(&path, &src).unwrap();
        review(&app, "passed");
        fs::remove_file(path).unwrap();
        let r = review(&app, "reviewRequired");
        assert_eq!(r["testChanges"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn an_obsolete_standard_import_cannot_shadow_an_unrelated_current_binding() {
    let src = "use std.math.min\n\nfn amount() -> Int => min(7, 9)\n\nfn test_amount() => assert(amount() == 7)\n";
    let (_temp, app) = pair(
        src,
        &src.replace(
            "use std.math.min",
            "fn min(_ a: Int, _ b: Int) -> Int\n  if a < b\n    a\n  else\n    b",
        ),
    );
    review(&app, "passed");
}

#[test]
fn require_review_when_an_inline_expected_constant_changes() {
    let src = "const expected = 7\n\nfn amount() -> Int => 7\n\nfn test_amount() => assert(amount() == expected)\n";
    let (_temp, app) = pair(src, &src.replace('7', "8"));
    let report = review(&app, "reviewRequired");
    assert_eq!(report["testChanges"][0]["name"], "demo.expected");
    assert_eq!(report["testChanges"][0]["subject"], "fixture");
}

#[test]
fn doc_examples_ignore_layout_only_pipeline_continuations() {
    let src = "## ```panda\n## let valid = amount() |> good?($)\n## assert(valid)\n## ```\npub fn amount() -> Int => 7\n\npub fn good?(_ n: Int) => n == 7\n";
    let (_temp, app) = pair(src, &src.replace(" |>", "\n##   |>"));
    review(&app, "passed");
}

#[test]
fn matching_version_numbers_do_not_hide_changes_to_the_locked_source() {
    let src = "fn test_ok()\n  assert(true)\n";
    let (temp, app) = pair(src, src);
    let dep = temp.package("dep", true);
    copy_sources(&dep, &temp.0.join("previous/dep"));
    let old = temp.0.join("previous/demo");
    copy_sources(&app, &old);
    fs::write(dep.join("src/extra.panda"), "pub fn flag?() => true\n").unwrap();
    for path in [&old, &app] {
        edit_dependency(path, "dep", Some(("../dep", "*"))).unwrap();
    }
    let r = json_output(&app, &["review", "../previous/demo", "--json"], 1);
    assert_eq!(r["status"], "reviewRequired");
    let dep = &r["dependencyChanges"][0];
    assert_eq!(dep["changedFields"], json!(["checksum"]));
    assert_eq!(dep["beforeVersion"], dep["afterVersion"]);
}

#[test]
fn protecting_a_private_business_rule_traces_its_dependencies() {
    let src = "const cutoff = 18\n\nfn adult?(_ age: Int) => age >= cutoff\n\nfn eligible?(_ age: Int) => adult?(age)\n\nfn test_eligible() => assert(eligible?(29))\n";
    let (_temp, app) = pair(src, &src.replace("18", "16"));
    review(&app, "passed");
    let r = json_output(
        &app,
        &[
            "review",
            "../old",
            "--protect",
            "eligible?",
            "--protect",
            "demo.cutoff",
            "--json",
        ],
        1,
    );
    assert_eq!(r["status"], "reviewRequired");
    assert_eq!(r["replay"]["status"], "passed");
    assert_eq!(r["diff"]["changes"], json!([]));
    let protected = r["protected"].as_array().unwrap();
    assert_eq!(protected.len(), 2);
    for selected in protected {
        assert_eq!(selected["changes"][0]["name"], "demo.cutoff", "{selected}");
        assert_eq!(selected["changes"][0]["kind"], "changed");
        assert_eq!(
            selected["changes"][0]["constantChange"],
            json!({"type":"Int","before":"18","after":"16"})
        );
    }
    let out = panda(&app, &["review", "../old", "--protect", "eligible?"], 1);
    let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
    assert!(text.contains("changed demo.cutoff  18 -> 16"));
    assert!(text.contains("baseline replay  1 test, 0 failed"));
}

#[test]
fn protected_scalar_evidence_retains_precision_and_omits_string_contents() {
    let src = "const amount = 9007199254740993\n\nconst enabled = false\n\nconst label = \"before\"\n\nfn test_ok() => assert(true)\n";
    let after = src
        .replace("0993", "0994")
        .replace("false", "true")
        .replace("before", "after");
    let (_temp, app) = pair(src, &after);
    let result = json_output(
        &app,
        &[
            "review",
            "../old",
            "--protect",
            "amount",
            "--protect",
            "enabled",
            "--protect",
            "label",
            "--json",
        ],
        1,
    );
    assert_eq!(result["status"], "reviewRequired");
    let changes = &result["protected"];
    assert_eq!(
        changes[0]["changes"][0]["constantChange"]["before"],
        "9007199254740993"
    );
    assert_eq!(
        changes[0]["changes"][0]["constantChange"]["after"],
        "9007199254740994"
    );
    assert_eq!(
        changes[1]["changes"][0]["constantChange"],
        json!({"type":"Bool","before":"false","after":"true"})
    );
    let label = &changes[2]["changes"][0];
    assert_eq!(label["name"], "demo.label");
    assert!(label.get("constantChange").is_none());
}

#[test]
fn symbolic_protection_follows_baseline_identity_and_keeps_unrelated_edits_free() {
    let src = "fn fee() -> Int => 5\n\nfn free() -> Int => 9\n\nfn test_ok() => assert(true)\n";
    let (_temp, app) = pair(
        src,
        &src.replace("=> 9", "=> 8")
            .replace("fn fee", "# Policy\nfn fee"),
    );
    let args = ["review", "../old", "--protect", "fee", "--json"];
    let r = json_output(&app, &args, 0);
    assert_eq!(r["protected"][0], json!({"name":"demo.fee","changes":[]}));
    let text = String::from_utf8(panda(&app, &args[..4], 0).stdout).unwrap();
    assert!(text.contains("protected demo.fee  unchanged"));
    fs::write(
        app.join("src/main.panda"),
        src.replace("fn fee", "fn renamed"),
    )
    .unwrap();
    let removed = json_output(&app, &args, 1);
    assert_eq!(removed["protected"][0]["changes"][0]["kind"], "removed");
    json_output(
        &app,
        &["review", "../old", "--protect", "renamed", "--json"],
        1,
    );
    panda(&app, &["review", "../old", "--protect"], 2);
    panda(
        &app,
        &["review", "../old", "--protect", "fee", "--protect", "fee"],
        2,
    );
    panda(&app, &["diff", "../old", "--protect", "fee"], 2);
}
