//! Validate the same serialized responses that consumers read, with local refs only.
use super::*;
use jsonschema::{Resource, Validator};
use panda_lang::Code;
use std::{collections::BTreeMap, sync::LazyLock};

static SCHEMAS: LazyLock<BTreeMap<String, Validator>> = LazyLock::new(|| {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/v1");
    let mut resources = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let file = entry.unwrap().path();
        let Some(name) = file
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_suffix(".schema.json")
        else {
            continue;
        };
        let schema: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        jsonschema::meta::validate(&schema).unwrap();
        resources.insert(name.to_owned(), schema);
    }
    let uri = |name: &str| format!("file:///schemas/v1/{name}.schema.json");
    resources
        .iter()
        .map(|(name, schema)| {
            let mut options = jsonschema::options().with_base_uri(uri(name));
            for (other, value) in &resources {
                if other != name {
                    options =
                        options.with_resource(uri(other), Resource::from_contents(value.clone()));
                }
            }
            let validator = options
                .build(schema)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            (name.clone(), validator)
        })
        .collect()
});

fn command_schema(command: &str) -> &'static Validator {
    let name = match command {
        "fmt" | "fix" => "edit",
        other => other,
    };
    &SCHEMAS[name]
}

pub(super) fn validate(command: &str, report: &Value) {
    if let Err(error) = command_schema(command).validate(report) {
        panic!("{command}: {error} at {}\n{report}", error.instance_path());
    }
}

#[test]
fn diagnostic_schema_matches_the_compiler_catalog_exactly() {
    let schema = &SCHEMAS["diagnostic"];
    let definition: Value =
        serde_json::from_str(include_str!("../../schemas/v1/diagnostic.schema.json")).unwrap();
    let mut codes = std::collections::BTreeSet::new();
    let mut kinds = std::collections::BTreeSet::new();
    for &Code(code, kind) in Code::ALL {
        assert!(codes.insert(code), "duplicate code {code}");
        assert!(kinds.insert(kind), "duplicate kind {kind}");
        let mut item = json!({
            "code": code, "kind": kind, "message": "example", "severity": "error",
            "primary": {"file": "sample.panda", "startByte": 0, "endByte": 1}
        });
        match code {
            "E1003" => {
                item["causeCode"] = json!("E0100");
                item["causeKind"] = json!("syntax_error");
            }
            "E0704" => {
                item["feature"] = json!("Buffer");
                item["requested"] = json!("Float");
                item["supported"] = json!(["Int", "Byte"]);
            }
            "E0703" => item["pass"] = json!("ownership"),
            "E0806" | "E0807" => {
                item["restriction"] = json!("HeapAlloc");
                item["operation"] = json!("example");
                item["callPath"] = json!(["read", "helper"]);
            }
            "E0901" | "E0902" => {
                item["name"] = json!("example");
                item["declaration"] = json!("name");
                item["expected"] = json!(if code == "E0901" {
                    "snake_case"
                } else {
                    "UpperCamelCase"
                });
            }
            "E0904" => {
                item["declaredEffects"] = json!(["Console"]);
                item["requiredEffects"] = json!([]);
                item["unusedEffects"] = json!(["Console"]);
            }
            _ => {}
        }
        validate("diagnostic", &item);
        for &Code(_, candidate) in Code::ALL {
            item["kind"] = json!(candidate);
            assert_eq!(
                schema.is_valid(&item),
                candidate == kind,
                "{code} / {candidate}"
            );
        }
        item["kind"] = json!("unknown_kind");
        assert!(!schema.is_valid(&item));
        item["kind"] = json!(kind);
        item["code"] = json!("E0999");
        assert!(!schema.is_valid(&item));
    }
    assert_eq!(
        definition["oneOf"].as_array().unwrap().len(),
        Code::ALL.len()
    );
}

#[test]
fn diagnostic_schema_checks_optional_call_context() {
    let temp = Temp::new();
    fs::write(
        temp.0.join("sample.panda"),
        "fn main()\n  discard path.join(\"a\", \"b\")\n",
    )
    .unwrap();
    let report = json_output(&temp.0, &["check", "--json", "sample.panda"], 1);
    for (key, invalid) in [
        ("callSignature", json!("")),
        ("catalogFilter", json!(["std.path"])),
        (
            "importCandidate",
            json!({"path":"std.path", "name":"std.path.join"}),
        ),
    ] {
        let mut malformed = report.clone();
        malformed["diagnostics"][0][key] = invalid;
        assert!(!SCHEMAS["check"].is_valid(&malformed), "{malformed}");
    }
}

#[test]
fn schema_examples_and_runtime_profile_match_real_commands() {
    let temp = Temp::new();
    let guide = include_str!("../../docs/tooling/agent-interface.md");
    let mut examples = guide
        .split("```json")
        .skip(1)
        .map(|chunk| serde_json::from_str::<Value>(chunk.split("```").next().unwrap()).unwrap());
    for (cmd, source) in [
        ("check", "fn main()\n  uses Console\n\n  print(7)"),
        ("lint", "fn main()\n  uses Console\n\n  do print(unknown)\n"),
    ] {
        fs::write(temp.0.join("sample.panda"), source).unwrap();
        let report = json_output(&temp.0, &[cmd, "sample.panda", "--json"], 1);
        assert_eq!(report, examples.next().unwrap());
    }
    fs::write(
        temp.0.join("memory.panda"),
        include_str!("../../examples/0.3/exclusive.panda"),
    )
    .unwrap();
    let run = panda(&temp.0, &["run", "memory.panda", "--profile", "memory"], 0);
    let report: Value = serde_json::from_slice(&run.stderr).unwrap();
    validate("memory-profile", &report);
    assert!(!report["sites"].as_array().unwrap().is_empty());
}

#[test]
fn schemas_cover_input_errors_partial_queries_and_document_files() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for cmd in ["check", "lint", "fmt", "fix", "doc", "test", "verify"] {
        json_output(&app, &[cmd, "missing", "--json"], 1);
    }
    json_output(&app, &["inspect", "missing", "--json"], 1);
    json_output(&app, &["diff", "missing", "--json"], 1);
    panda(&app, &["doc", "-o", "api.json", "--json"], 0);
    validate(
        "doc",
        &serde_json::from_slice(&fs::read(app.join("api.json")).unwrap()).unwrap(),
    );
    fs::write(
        app.join("src/main.panda"),
        "fn main()\n  uses Console\n\n  do print(unknown)\n",
    )
    .unwrap();
    let partial = json_output(&app, &["inspect", "square", "--json"], 0);
    assert_eq!(partial["checked"], false);
    assert_eq!(partial["diagnostics"][0]["code"], "E0201");
}

#[test]
fn inspect_schema_requires_the_selected_view_and_its_payload() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let schema = &SCHEMAS["inspect"];
    for (view, payload) in [
        ("declaration", "bodyRequirements"),
        ("refs", "references"),
        ("callers", "references"),
        ("impact", "affected"),
        ("memory", "memory"),
    ] {
        let flag = format!("--{view}");
        let mut args = vec!["inspect", "square", "--json"];
        if view != "declaration" {
            args.push(&flag);
        }
        let report = json_output(&app, &args, 0);
        assert_eq!(report["view"], view);
        for key in ["view", payload] {
            let mut incomplete = report.clone();
            incomplete.as_object_mut().unwrap().remove(key);
            assert!(!schema.is_valid(&incomplete), "{view} without {key}");
        }
        if view == "memory" {
            let mut incomplete = report.clone();
            incomplete
                .as_object_mut()
                .unwrap()
                .remove("bodyRequirements");
            assert!(!schema.is_valid(&incomplete));
            incomplete.as_object_mut().unwrap().remove("memory");
            assert!(!schema.is_valid(&incomplete));
        }
        if view == "refs" {
            let mut mislabeled = report.clone();
            mislabeled["view"] = json!("callers");
            assert!(!schema.is_valid(&mislabeled)); // Includes the import in main.
        }
        args[1] = "missing";
        let mut error = json_output(&app, &args, 1);
        assert_eq!(error["view"], view);
        error[payload] = report[payload].clone();
        assert!(!schema.is_valid(&error));
    }
    fs::write(module_path(&app, "data"), "pub type Item\n  id: Int\n").unwrap();
    let mut item = json_output(&app, &["inspect", "Item", "--json"], 0);
    assert!(item.get("bodyRequirements").is_none());
    item["view"] = json!("unknown");
    assert!(!schema.is_valid(&item));
    fs::write(
        app.join("src/main.panda"),
        "fn main()\n  uses Console\n\n  do print(unknown)\n",
    )
    .unwrap();
    let partial = json_output(&app, &["inspect", "Item", "--refs", "--json"], 0);
    assert_eq!(partial["view"], "refs");
    assert_eq!(partial["checked"], false);
    assert_eq!(partial["references"], json!([]));
    let failed = json_output(&app, &["inspect", "square", "--memory", "--json"], 1);
    assert_eq!(failed["view"], "memory");
}

#[test]
fn impact_witnesses_exclude_imports_but_retain_calls_across_modules() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let refs = json_output(&app, &["inspect", "square", "--refs", "--json"], 0);
    let mut import = refs["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "import")
        .unwrap()
        .clone();
    import["depth"] = json!(1);
    let mut impact = json_output(&app, &["inspect", "square", "--impact", "--json"], 0);
    let affected = impact["affected"].as_array().unwrap();
    assert!(
        affected
            .iter()
            .any(|r| r["kind"] == "call" && r["from"] == "demo.main")
    );
    assert!(affected.iter().all(|r| r["kind"] != "import"));
    impact["affected"] = json!([import]);
    assert!(!SCHEMAS["inspect"].is_valid(&impact));

    fs::write(
        app.join("src/math/square.panda"),
        "pub fn square(_ n: Int) -> Int\n  true\n",
    )
    .unwrap();
    let mut check = json_output(&app, &["check", "--json"], 1);
    assert!(check["diagnostics"][0]["reviewImpact"].is_array());
    check["diagnostics"][0]["reviewImpact"] = json!([import]);
    assert!(!SCHEMAS["check"].is_valid(&check));
}

#[test]
fn checked_effects_are_arrays_and_partial_effects_can_be_unknown() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let api = module_path(&app, "api");
    fs::write(&api, "pub effects Output = Console\n").unwrap();
    for args in [
        &["inspect", "square", "--json"][..],
        &["inspect", "square", "--memory", "--json"],
        &["inspect", "square", "--refs", "--json"],
        &["inspect", "square", "--callers", "--json"],
        &["inspect", "Output", "--impact", "--json"],
    ] {
        let mut report = json_output(&app, args, 0);
        assert_eq!(report["checked"], true);
        assert!(report["symbol"]["contract"]["effects"].is_array());
        report["symbol"]["contract"]["effects"] = Value::Null;
        assert!(!SCHEMAS["inspect"].is_valid(&report), "{args:?}");
    }
    let mut doc = json_output(&app, &["doc", "--json"], 0);
    doc["symbols"][0]["contract"]["effects"] = Value::Null;
    assert!(!SCHEMAS["doc"].is_valid(&doc));
    fs::write(
        &api,
        "pub effects Output = Missing\npub fn show()\n  uses Output\n  do print(1)\n",
    )
    .unwrap();
    for name in ["Output", "show"] {
        let report = json_output(&app, &["inspect", name, "--json"], 0);
        assert_eq!(report["checked"], false);
        assert_eq!(
            report["symbol"]["contract"].get("effects"),
            Some(&Value::Null)
        );
    }
}

#[test]
fn verify_schema_reserves_stage_fields_for_blocked_and_skipped() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let schema = &SCHEMAS["verify"];
    let main = app.join("src/main.panda");
    let passed = json_output(&app, &["verify", "--json"], 0);
    let mut invalid = passed.clone();
    invalid["host"] = json!("unknown");
    assert!(!schema.is_valid(&invalid));
    fs::write(&main, "fn main()\n  uses Console\n\n  do print(unknown)\n").unwrap();
    let blocked = json_output(&app, &["verify", "--json"], 1);
    fs::remove_file(app.join("src/math/square_test.panda")).unwrap();
    fs::write(&main, "fn main()\n  uses Console\n\n  do print(1)\n").unwrap();
    let skipped = json_output(&app, &["verify", "--json"], 0);
    for (report, stage, field) in [
        (&passed, "lint", "prerequisite"),
        (&passed, "test", "reason"),
        (&blocked, "check", "reason"),
        (&blocked, "check", "prerequisite"),
        (&blocked, "lint", "reason"),
        (&skipped, "test", "prerequisite"),
    ] {
        let mut invalid = report.clone();
        invalid["stages"][stage][field] = json!("check");
        assert!(!schema.is_valid(&invalid), "{stage} with {field}");
    }
    for (mut report, stage, key) in [
        (blocked, "lint", "prerequisite"),
        (skipped, "test", "reason"),
    ] {
        report["stages"][stage].as_object_mut().unwrap().remove(key);
        assert!(!schema.is_valid(&report));
    }
}

#[test]
fn verify_schema_ties_diagnostics_to_the_stage_that_produced_them() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let schema = &SCHEMAS["verify"];
    let verify = |source| {
        fs::write(app.join("src/main.panda"), source).unwrap();
        json_output(&app, &["verify", "--json"], 1)
    };
    let mut blocked = verify("fn main()\n  uses Console\n\n  do   print(unknown)\n");
    let check_error = blocked["diagnostics"][0].clone();
    assert_eq!(check_error["code"], "E0201");
    let mut executed = verify("fn test_result()\n  assert(false)\n");
    assert_eq!(executed["stages"]["check"]["status"], "passed");
    executed["diagnostics"] = json!([check_error]);
    assert!(!schema.is_valid(&executed));

    // A malformed test declaration can coexist with an independent lint error.
    let mut setup = verify("use math.square\nfn test_wrong() -> Int\n  1\n");
    assert_eq!(setup["tests"], json!([]));
    assert_eq!(setup["diagnostics"][0]["code"], "E0903");
    assert_eq!(setup["diagnostics"][1]["code"], "E1001");
    blocked["diagnostics"][1] = setup["diagnostics"][0].clone();
    assert!(!schema.is_valid(&blocked)); // Semantic lint was blocked.
    executed["diagnostics"] = json!([setup["diagnostics"][1]]);
    assert!(!schema.is_valid(&executed)); // Test results exclude setup errors.
    setup["diagnostics"][1] = check_error;
    assert!(!schema.is_valid(&setup));
    setup["diagnostics"].as_array_mut().unwrap().pop();
    assert!(!schema.is_valid(&setup)); // A lint error cannot explain missing tests.
}

fn test_setup_error() -> Value {
    json!({
        "code": "E1002", "kind": "test_setup_error", "severity": "error",
        "message": "missing test export",
        "primary": {"file": ".", "startByte": 0, "endByte": 0}
    })
}

#[test]
fn check_and_test_setup_diagnostics_cannot_change_stages() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    fs::write(&main, "fn test_wrong() -> Int\n  1\n").unwrap();
    json_output(&app, &["check", "--json"], 0);
    let mut setup = json_output(&app, &["verify", "--json"], 1);
    let mut test = json_output(&app, &["test", "--json"], 1);
    assert_eq!(setup["diagnostics"], test["diagnostics"]);
    let signature = test["diagnostics"][0].clone();
    assert_eq!(signature["code"], "E1001");
    fs::write(&main, "fn f() -> Int\n  true\n").unwrap();
    let mut failed_check = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(failed_check["diagnostics"][0]["code"], "E0301");
    let type_error = failed_check["diagnostics"].clone();
    assert_eq!(
        json_output(&app, &["test", "--json"], 1)["diagnostics"][0]["code"],
        "E0301"
    );
    fs::write(app.join("Panda.lock"), "# stale\n").unwrap();
    let stale = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(stale["diagnostics"][0]["code"], "E0001");
    for diagnostic in [signature, test_setup_error()] {
        for pair in [
            json!([type_error[0], diagnostic]),
            json!([diagnostic, type_error[0]]),
            json!([diagnostic, diagnostic]),
        ] {
            test["diagnostics"] = pair;
            assert!(!SCHEMAS["test"].is_valid(&test));
        }
        test["diagnostics"] = json!([diagnostic]);
        setup["diagnostics"] = test["diagnostics"].clone();
        failed_check["diagnostics"] = test["diagnostics"].clone();
        validate("test", &test);
        validate("verify", &setup);
        assert!(!SCHEMAS["check"].is_valid(&test));
        assert!(!SCHEMAS["verify"].is_valid(&failed_check));
        test["diagnostics"][0]["kind"] = json!("type_mismatch");
        assert!(!SCHEMAS["test"].is_valid(&test));
    }
    for diagnostics in [type_error, stale["diagnostics"].clone()] {
        setup["diagnostics"] = diagnostics;
        assert!(!SCHEMAS["verify"].is_valid(&setup));
    }
}

#[test]
fn command_errors_and_partial_queries_exclude_test_and_lint_diagnostics() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    rename_package(&temp.package("old", false), "demo");
    let main = app.join("src/main.panda");
    fs::write(&main, "fn test_bad() -> Int\n  1\n").unwrap();
    let signature = json_output(&app, &["test", "--json"], 1);
    assert_eq!(signature["diagnostics"][0]["code"], "E1001");
    fs::write(&main, "fn main()\n  uses Console\n\n  do   print(1)\n").unwrap();
    let lint = json_output(&app, &["lint", "--json"], 1);
    assert_eq!(lint["diagnostics"][0]["code"], "E0905");
    let mut input = json_output(&app, &["lint", "missing", "--json"], 1);
    input["diagnostics"]
        .as_array_mut()
        .unwrap()
        .push(lint["diagnostics"][0].clone());
    assert!(!SCHEMAS["lint"].is_valid(&input));

    fs::write(&main, "fn main()\n  uses Console\n\n  do print(unknown)\n").unwrap();
    for (command, argument, exit) in [
        ("check", "missing", 1),
        ("fmt", "missing", 1),
        ("fix", "missing", 1),
        ("doc", "missing", 1),
        ("inspect", "missing", 1),
        ("diff", "missing", 1),
        ("inspect", "square", 0),
        ("diff", "../old", 0),
    ] {
        let mut report = json_output(&app, &[command, argument, "--json"], exit);
        if exit == 0 {
            assert_eq!(report["checked"], false);
        }
        let schema = command_schema(command);
        let original = report["diagnostics"][0].clone();
        for invalid in [
            json!([original, original]),
            signature["diagnostics"].clone(),
            json!([test_setup_error()]),
            lint["diagnostics"].clone(),
        ] {
            report["diagnostics"] = invalid;
            assert!(!schema.is_valid(&report), "{command} {argument}: {report}");
        }
    }
}

#[test]
fn diff_schema_requires_checked_validator_and_host_evidence() {
    let source = "pub type Age = Int where valid?(@)\n\nfn valid?(_ n: Int) => n >= 18\n";
    let (temp, project) = program(&[("main", source)]);
    let app = project.directory();
    copy_sources(app, &temp.0.join("old"));
    let main = app.join("src/main.panda");
    let diff = || json_output(app, &["diff", "../old", "--json"], 0);
    fs::write(
        &main,
        format!("{}\nfn main() => ()\n", source.replace(">=", ">")),
    )
    .unwrap();
    let mut report = diff();
    let entry = report
        .as_object_mut()
        .unwrap()
        .remove("entryHostChange")
        .unwrap();
    let schema = command_schema("diff");
    for paths in [
        json!([]),
        json!(["fields/0"]),
        json!(["/fields/~2"]),
        json!(["/base", "/base"]),
    ] {
        let mut invalid = report.clone();
        invalid["changes"][0]["changedPaths"] = paths;
        assert!(!schema.is_valid(&invalid));
    }
    let mut malformed = report.clone();
    let scalar = json!({"type":"Int", "before":"18", "after":"16"});
    let entry_change = &mut malformed["changes"][0]["validatorChanges"][0];
    entry_change["constantChange"] = scalar;
    assert!(schema.is_valid(&malformed));
    malformed["changes"][0]["validatorChanges"][0]["constantChange"]["before"] = json!(18);
    assert!(!schema.is_valid(&malformed));
    let mut malformed = report.clone();
    malformed["changes"][0]["validatorChanges"][0]["kind"] = json!("added");
    assert!(!schema.is_valid(&malformed));
    malformed["changes"][0]["validatorChanges"] = json!([]);
    assert!(!schema.is_valid(&malformed));
    let mut malformed = report.clone();
    malformed["changes"][0]["after"]["validator"] = Value::Null;
    assert!(!schema.is_valid(&malformed));
    fs::write(&main, format!("{source}\nfn main() => invalid()\n")).unwrap();
    let mut partial = diff();
    assert_eq!(partial["checked"], false);
    partial["entryHostChange"] = entry;
    assert!(!schema.is_valid(&partial));
    report["checked"] = json!(false);
    report["diagnostics"] = partial["diagnostics"].clone();
    assert!(!schema.is_valid(&report));
}

#[test]
fn schemas_reject_invalid_versions_states_and_payloads() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let mut report = json_output(&app, &["verify", "--json"], 0);
    report["optionalFutureField"] = json!({"value": 1});
    assert!(SCHEMAS["verify"].is_valid(&report));
    report["version"] = json!(2);
    assert!(!SCHEMAS["verify"].is_valid(&report));
    report["version"] = json!(1);
    report["stages"]["lint"] = json!({"status":"blocked","prerequisite":"check"});
    assert!(!SCHEMAS["verify"].is_valid(&report));
    report["stages"]["lint"] = json!({"status":"passed"});
    report["tests"][0]["error"] = json!("unexpected error on a passing test");
    assert!(!SCHEMAS["verify"].is_valid(&report));
    report["tests"][0]["passed"] = json!(false);
    assert!(!SCHEMAS["verify"].is_valid(&report));
    let blocked = json!({"version":1,"ok":false,"diagnostics":[],"status":"blocked"});
    assert!(!SCHEMAS["lint"].is_valid(&blocked));
    fs::write(
        app.join("src/main.panda"),
        "fn main()\n  uses Console\n\n  do   print(unknown)\n",
    )
    .unwrap();
    let mut lint = json_output(&app, &["lint", "--json"], 1);
    assert!(!SCHEMAS["check"].is_valid(&lint));
    lint["diagnostics"][0]["kind"] = json!("unknown_name");
    assert!(!SCHEMAS["lint"].is_valid(&lint));
    lint["diagnostics"][0]["code"] = json!("E0201");
    assert!(!SCHEMAS["lint"].is_valid(&lint));
    let mut edit = json_output(&app, &["fmt", "--dry-run", "--json"], 0);
    edit["edits"][0]["replacements"][0]["startByte"] = json!(-1);
    assert!(!SCHEMAS["edit"].is_valid(&edit));
}

#[test]
fn capability_queries_identify_the_running_compiler_without_opening_the_project() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(app.join("Panda.toml"), "[broken").unwrap();
    let before = super::paths::snapshot(&app);

    let version = panda(&app, &["--version"], 0);
    assert!(version.stderr.is_empty());
    let banner = String::from_utf8(version.stdout).unwrap();
    let compiler = banner.trim_end().strip_prefix("panda ").unwrap();
    assert_eq!(compiler, env!("CARGO_PKG_VERSION"));
    let catalog = json_output(&app, &["capabilities", "--json"], 0);
    assert_eq!(catalog["compiler"], compiler);
    assert_eq!(catalog["filter"], Value::Null);
    assert!(catalog.get("mode").is_none());
    assert_eq!(catalog["language"]["sourceExtension"], ".panda");

    let symbols = catalog["symbols"].as_array().unwrap();
    for name in ["std.fs.read", "Array.get"] {
        let query = json_output(&app, &["capabilities", name, "--json"], 0);
        for key in ["compiler", "version", "targets", "limits"] {
            assert_eq!(query[key], catalog[key], "{name}: {key}");
        }
        assert_eq!(query["filter"], name);
        assert!(query.get("mode").is_none());
        assert!(query.get("language").is_none());
        let entry = symbols.iter().find(|item| item["name"] == name).unwrap();
        assert_eq!(query["symbols"], json!([entry]));
    }
    let short = json_output(&app, &["capabilities", "--find", "JoIn", "--json"], 0);
    assert_eq!(short["mode"], "find");
    assert_eq!(short["filter"], "JoIn");
    assert!(short.get("language").is_none());
    let joins: Vec<_> = symbols
        .iter()
        .filter(|item| {
            matches!(
                item["name"].as_str(),
                Some("std.path.join" | "std.text.join")
            )
        })
        .collect();
    assert_eq!(short["symbols"], json!(joins));
    for patch in [
        json!({"mode": "prefix"}),
        json!({"filter": null}),
        json!({"language": catalog["language"]}),
        json!({"symbols": [symbols.iter().find(|s| s["kind"] == "type").unwrap()]}),
    ] {
        let mut invalid = short.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(!SCHEMAS["capabilities"].is_valid(&invalid));
    }
    assert_eq!(super::paths::snapshot(&app), before);
}

#[test]
fn capability_inventory_matches_imports_and_unsupported_diagnostics() {
    let temp = Temp::new();
    let report = json_output(&temp.0, &["capabilities", "--json"], 0);
    let language = &report["language"];
    for (field, value) in [
        ("reservedWords", "fails"),
        ("symbols", "..="),
        ("escapeCodes", "n"),
        ("identifierSuffixes", "?"),
    ] {
        assert!(language[field].as_array().unwrap().contains(&json!(value)));
    }
    let symbols = report["symbols"].as_array().unwrap();
    assert!(
        symbols
            .windows(2)
            .all(|w| w[0]["name"].as_str() < w[1]["name"].as_str())
    );
    let std: Vec<_> = symbols
        .iter()
        .filter(|s| s.get("receiver").is_none())
        .filter_map(|s| s["name"].as_str().filter(|n| n.starts_with("std.")))
        .collect();
    let mut documented = vec![];
    for line in include_str!("../../docs/language/programs.md")
        .split("### Importable modules")
        .nth(1)
        .unwrap()
        .split("### Host-backed")
        .next()
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("| `std."))
    {
        let parts: Vec<_> = line.split('`').skip(1).step_by(2).collect();
        documented.extend(parts[1..].iter().map(|m| format!("{}.{m}", parts[0])));
    }
    documented.sort();
    assert_eq!(std, documented);
    let result = json_output(&temp.0, &["capabilities", "std.fs.read", "--json"], 0);
    assert_eq!(
        result["symbols"][0]["signature"],
        "read(_ path: String) -> String"
    );
    assert_eq!(result["symbols"][0]["uses"], json!(["FileSystem.Read"]));
    assert_eq!(result["symbols"][0]["fails"], json!(["std.fs.FileError"]));
    let line =
        &json_output(&temp.0, &["capabilities", "std.io.read_line", "--json"], 0)["symbols"][0];
    assert_eq!(line["signature"], "read_line() -> Option[String]");
    assert_eq!(line["uses"], json!(["Console"]));
    assert_eq!(line["fails"], json!(["InputError"]));
    assert_eq!(
        json_output(&temp.0, &["capabilities", "std.f", "--json"], 0)["symbols"],
        json!([])
    );
    for (container, requested, code) in [
        (
            "Buffer",
            "View[Int]",
            "fn main()\n  let b = Buffer[View[Int]](2, 0)\n",
        ),
        (
            "View",
            "Buffer[String]",
            "fn show(_ a: View[Buffer[String]])\n  discard a\n\nfn main()\n  discard 1\n",
        ),
        (
            "Buffer",
            "Buffer[Int]",
            "fn main()\n  let b: Buffer[Buffer[Int]] = Buffer(1, 1)\n",
        ),
    ] {
        fs::write(temp.0.join("input.panda"), code).unwrap();
        let issue = &json_output(&temp.0, &["check", "input.panda", "--json"], 1)["diagnostics"][0];
        assert_eq!(issue["kind"], "unsupported_feature", "{issue}");
        assert_eq!(issue["feature"], container);
        assert_eq!(issue["requested"], requested);
        let supported = &json_output(&temp.0, &["capabilities", container, "--json"], 0)["symbols"]
            [0]["constraints"];
        assert_eq!(&issue["supported"], supported);
    }
}

#[test]
fn collection_catalog_exposes_public_instance_calls() {
    let temp = Temp::new();
    let report = json_output(&temp.0, &["capabilities", "--json"], 0);
    let symbols = report["symbols"].as_array().unwrap();
    for symbol in symbols {
        let name = symbol["name"].as_str().unwrap();
        let instance = symbol["kind"] == "function"
            && name.rsplit_once('.').is_some_and(|(owner, _)| {
                !owner.starts_with("std.")
                    || symbols
                        .iter()
                        .any(|s| s["kind"] == "type" && s["name"] == owner)
            });
        assert_eq!(symbol.get("receiver").is_some(), instance, "{name}");
        if instance {
            assert_eq!(symbol["uses"], json!([]));
        }
    }
    for name in [
        "Array.write_next!",
        "Array.trim_last!",
        "Map.reindex!",
        "Map.close_gap!",
        "Map.shift_indices!",
        "View.set!",
        "String.length",
        "Storage",
    ] {
        assert!(!symbols.iter().any(|s| s["name"] == name));
    }
    let query = json_output(&temp.0, &["capabilities", "Array.get", "--json"], 0);
    assert_eq!(query["symbols"].as_array().unwrap().len(), 1);
    let get = &query["symbols"][0];
    assert_eq!(get["receiver"], "Array[T]");
    assert_eq!(get["signature"], "get(_ index: Int) -> Option[T]");

    let forms = |name: &str| {
        symbols.iter().find(|s| s["name"] == name).unwrap()["additionalForms"]
            .as_array()
            .unwrap()
            .iter()
    };
    assert!(
        forms("Buffer.get").any(|form| form["receiver"] == "Buffer[Byte]"
            && form["signature"] == "get(_ index: Int) -> Option[Int]")
    );
    assert!(
        forms("View.view").any(|form| form["signature"] == "view(start..end) -> View[T]"
            && form["fails"] == json!(["Bounds"]))
    );
}

#[test]
fn map_edits_report_public_calls_and_distinguish_clear_from_copying() {
    let temp = Temp::new();
    let app = temp.package("deletion", false);
    let source = r#"fn drop_key(mut _ table: Map[String, Int])
  discard table.remove!("x")

fn empty(mut _ table: Map[String, Int])
  table.clear!()

fn main()
  mut table = Map[String, Int]()
  table.set!("x", 1)
  drop_key(mut table)
  discard table.get_or_insert!("x", 2)
  table.merge!(table)
  empty(mut table)
"#;
    fs::write(app.join("src/main.panda"), source).unwrap();
    let report = json_output(&app, &["inspect", "drop_key", "--memory", "--json"], 0);
    assert_eq!(report["memory"]["counts"]["possibleCopy"], 1);
    assert_eq!(report["builtinCalls"][0]["name"], "Map.remove!");
    assert_eq!(report["builtinCalls"][0]["receiver"], "Map[String, Int]");
    let report = json_output(&app, &["inspect", "empty", "--memory", "--json"], 0);
    assert_eq!(report["memory"]["counts"]["possibleAllocation"], 1);
    assert!(report["memory"]["counts"].get("possibleCopy").is_none());
    assert_eq!(report["builtinCalls"][0]["name"], "Map.clear!");
    assert_eq!(report["builtinCalls"][0]["receiver"], "Map[String, Int]");
    let run = panda(&app, &["run", "--profile", "memory"], 0);
    let profile = serde_json::from_slice(&run.stderr).unwrap();
    validate("memory-profile", &profile);
    let sites = profile["sites"].as_array().unwrap();
    let main = json_output(&app, &["inspect", "main", "--json"], 0);
    for name in ["get_or_insert!", "merge!"] {
        assert!(
            main["builtinCalls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|call| call["name"] == format!("Map.{name}"))
        );
        let site = sites.iter().find(|site| site["operation"] == name).unwrap();
        assert_eq!(
            site["location"]["startByte"],
            source.find(&format!("table.{name}")).unwrap()
        );
    }
    for name in ["remove!", "clear!"] {
        let site = sites.iter().find(|site| site["operation"] == name).unwrap();
        assert_eq!(
            site["location"]["startByte"],
            source.find(&format!("table.{name}")).unwrap()
        );
        assert_eq!(site["allocations"], 0);
        assert_eq!(site["copiedBytes"], 0);
        assert_eq!(site["inPlaceWrites"], 3);
    }
}

#[test]
fn contract_clause_diagnostics_distinguish_order_duplicates_and_body_positions() {
    let temp = Temp::new();
    let path = temp.0.join("contracts.panda");
    for (body, name, reason, message) in [
        (
            "uses Console\n  fails Bounds",
            "fails",
            "order",
            "must precede 'uses'",
        ),
        (
            "forbids HeapAlloc\n  uses Console",
            "uses",
            "order",
            "must precede 'forbids'",
        ),
        (
            "fails Bounds\n  uses Console\n  fails Overflow",
            "fails",
            "duplicate",
            "with commas",
        ),
        (
            "uses Console\n  uses Clock",
            "uses",
            "duplicate",
            "with commas",
        ),
        (
            "forbids HeapAlloc\n  forbids HeapAlloc",
            "forbids",
            "duplicate",
            "with commas",
        ),
        (
            "discard 1\n  fails Bounds",
            "fails",
            "position",
            "before the body",
        ),
    ] {
        let program = format!("fn main()\n  {body}\n  ()\n");
        fs::write(&path, &program).unwrap();
        let issue =
            &json_output(&temp.0, &["check", "contracts.panda", "--json"], 1)["diagnostics"][0];
        assert_eq!(issue["code"], "E0100", "{issue}");
        assert_eq!(issue["contractClause"], name);
        assert_eq!(issue["contractViolation"], reason);
        assert_eq!(issue["contractOrder"], json!(["fails", "uses", "forbids"]));
        assert!(
            issue["message"].as_str().unwrap().contains(message),
            "{issue}"
        );
        if reason != "position" {
            assert_eq!(issue["related"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn collections_catalog_inspection_and_memory_sites_match_sdk_calls() {
    let temp = Temp::new();
    let app = temp.package("stats", false);
    let source = r#"use std.collections

fn main()
  let rows = [3, 3, 2]
  discard collections.sorted?(rows)
  discard collections.frequencies(rows)
  let ordered = collections.sorted(rows)
  discard collections.min_index(rows)
  discard collections.max_index(rows)
  discard collections.merge_sorted(ordered, ordered)
  discard collections.lower_bound(ordered, 3)
  discard collections.upper_bound(ordered, 3)
  discard collections.unique(rows)
  discard collections.unique?(rows)
  discard collections.duplicates(rows)
  discard collections.union(rows, rows)
  discard collections.intersection(rows, rows)
  discard collections.difference(rows, rows)
  discard collections.symmetric_difference(rows, rows)
  discard collections.subset?(rows, rows)
  discard collections.disjoint?(rows, rows)
"#;
    fs::write(app.join("src/main.panda"), source).unwrap();
    for (name, returns, constraints) in [
        ("std.collections.sorted?", "Bool", json!([])),
        ("std.collections.min_index", "Option[Int]", json!([])),
        ("std.collections.max_index", "Option[Int]", json!([])),
        (
            "std.collections.merge_sorted",
            "Array[T]",
            json!(["both inputs sorted by T.before?"]),
        ),
        (
            "std.collections.lower_bound",
            "Int",
            json!(["items sorted by T.before?"]),
        ),
        (
            "std.collections.upper_bound",
            "Int",
            json!(["items sorted by T.before?"]),
        ),
        ("std.collections.unique?", "Bool", json!(["T is a Map key"])),
        (
            "std.collections.duplicates",
            "Array[T]",
            json!(["T is a Map key"]),
        ),
        ("std.collections.subset?", "Bool", json!(["T is a Map key"])),
        (
            "std.collections.disjoint?",
            "Bool",
            json!(["T is a Map key"]),
        ),
        (
            "std.collections.union",
            "Array[T]",
            json!(["T is a Map key"]),
        ),
        (
            "std.collections.intersection",
            "Array[T]",
            json!(["T is a Map key"]),
        ),
        (
            "std.collections.symmetric_difference",
            "Array[T]",
            json!(["T is a Map key"]),
        ),
        (
            "std.collections.difference",
            "Array[T]",
            json!(["T is a Map key"]),
        ),
        (
            "std.collections.frequencies",
            "Map[T, Int]",
            json!(["T is a Map key"]),
        ),
    ] {
        let catalog = json_output(&app, &["capabilities", name, "--json"], 0);
        let item = &catalog["symbols"][0];
        assert_eq!(item["name"], name);
        assert_eq!(item["constraints"], constraints);
        for key in ["fails", "uses", "forbids"] {
            assert_eq!(item[key], json!([]));
        }
        let inspect = json_output(&app, &["inspect", name, "--json"], 0);
        let contract = &inspect["symbol"]["contract"];
        assert_eq!(contract["returns"], returns);
        assert_eq!(contract["typeParameters"], json!(["T"]));
        if matches!(
            name,
            "std.collections.sorted?"
                | "std.collections.min_index"
                | "std.collections.max_index"
                | "std.collections.merge_sorted"
                | "std.collections.lower_bound"
                | "std.collections.upper_bound"
        ) {
            assert_eq!(contract["bounds"]["T"], "std.collections.Ordered");
        }
        let arity = match name {
            "std.collections.sorted?"
            | "std.collections.min_index"
            | "std.collections.max_index"
            | "std.collections.frequencies"
            | "std.collections.unique?"
            | "std.collections.duplicates" => 1,
            _ => 2,
        };
        let params = contract["parameters"].as_array().unwrap();
        assert_eq!(params.len(), arity);
        assert_eq!(params[0]["type"], "Array[T]");
        if arity == 2 {
            let expected = if name.ends_with("_bound") {
                "T"
            } else {
                "Array[T]"
            };
            assert_eq!(params[1]["type"], expected);
        }
        assert_eq!(inspect["bodyRequirements"]["effects"], json!([]));
        let callers = json_output(&app, &["inspect", name, "--callers", "--json"], 0);
        assert_eq!(callers["references"][0]["from"], "stats.main");
    }
    let run = panda(&app, &["run", "--profile", "memory"], 0);
    let profile = serde_json::from_slice(&run.stderr).unwrap();
    validate("memory-profile", &profile);
    let sites = profile["sites"].as_array().unwrap();
    for op in [
        "sorted",
        "merge_sorted",
        "unique",
        "unique?",
        "duplicates",
        "frequencies",
        "union",
        "intersection",
        "difference",
        "symmetric_difference",
        "subset?",
        "disjoint?",
    ] {
        assert!(sites.iter().any(|site| site["operation"] == op));
    }
}

#[test]
fn inspect_reports_mutation_from_checked_storage_and_result_types() {
    let source = r#"alias Rows = Array[Buffer[Byte]]

fn empty(_ size: Int, mut _ rows: Rows, mut _ count: Int) -> Result[Int, Overflow]
  fails Bounds

  try rows.truncate!(size)
  count = size
  Err(Overflow)

fn set[T](mut _ values: Buffer[T], _ item: T)
  fails Bounds

  try values.set!(0, item)

fn reduce[T](mut _ items: Array[T])
  fails Bounds

  try items.truncate!(0)

fn forward[T](mut _ n: Int, _ item: T) -> T
  n = 9
  item

fn reset(mut _ count: Int)
  count = 0

fn decline[T](mut _ value: T)
  fails Bounds

  fail Bounds

fn main()
  fails Bounds
  uses Console

  mut rows: Rows = []
  rows.push!(take Buffer[Byte](1, 42))
  mut n = 3
  let result = try empty(0, mut rows, mut n)
  do print(result.err?())
  do print(rows.length())
  do print(n)
  let error: Result[Int, Bounds] = Err(Bounds)
  do print(forward(mut n, error).err?())
  do print(n)
  try reduce(mut rows)
  mut values = [1]
  try reduce(mut values)
  mut data = Buffer(3, 1)
  do print(decline(mut data).err?())
"#;
    let (_temp, project) = program(&[("main", source)]);
    let app = project.directory();
    assert_eq!(
        panda(app, &["run"], 0).stdout,
        b"true\n0\n0\ntrue\n9\ntrue\n"
    );
    let inspect = |name| json_output(app, &["inspect", name, "--json"], 0);
    let report = inspect("empty");
    let mutation = &report["mutation"];
    assert_eq!(
        *mutation,
        json!({
            "parameters": [
                {"index": 1, "protection": "rejectEscapeAfterWrite"},
                {"index": 2, "protection": "writeBackOnReturn"}
            ],
            "normalReturn": "commit", "escapingFailure": "preserve", "returnedErr": "commit"
        })
    );
    let memory = json_output(app, &["inspect", "empty", "--memory", "--json"], 0);
    assert_eq!(memory["mutation"], *mutation);
    let text = String::from_utf8(panda(app, &["inspect", "empty"], 0).stdout).unwrap();
    assert!(text.contains("Parameter 2  no failure may escape after an in-place write"));
    for (name, protection) in [
        ("set", "rejectEscapeAfterWrite"),
        ("reduce", "bySpecialization"),
        ("decline", "bySpecialization"),
    ] {
        assert_eq!(
            inspect(name)["mutation"]["parameters"][0]["protection"],
            protection
        );
    }
    assert_eq!(
        inspect("forward")["mutation"]["returnedErr"],
        "commitIfResult"
    );
    assert!(inspect("reset").get("mutation").is_none());
    let schema = &SCHEMAS["inspect"];
    let mut invalid = report.clone();
    invalid["mutation"]["returnedErr"] = json!("preserve");
    assert!(!schema.is_valid(&invalid));
    let mut invalid = report.clone();
    invalid["mutation"]["parameters"][0]["protection"] = json!("snapshot");
    assert!(!schema.is_valid(&invalid));
    for mut other in [
        inspect("main"),
        json_output(app, &["inspect", "empty", "--refs", "--json"], 0),
        json_output(app, &["inspect", "unknown", "--json"], 1),
    ] {
        assert!(other.get("mutation").is_none());
        other["mutation"] = mutation.clone();
        assert!(!schema.is_valid(&other));
    }

    // A potential in-place write before a failing operation invalidates the proof.
    fs::write(
        app.join("src/main.panda"),
        source.replace("try rows.truncate!", "rows.clear!()\n  try rows.truncate!"),
    )
    .unwrap();
    let mut partial = inspect("empty");
    assert_eq!(partial["checked"], false);
    assert_eq!(partial["diagnostics"][0]["code"], "E0804");
    assert!(partial.get("mutation").is_none());
    partial["mutation"] = mutation.clone();
    assert!(!schema.is_valid(&partial));
}

#[test]
fn inspect_exposes_checked_catalog_method_identities_by_call_site() {
    let temp = Temp::new();
    let app = temp.package("use_sites", false);
    let source = r#"fn count[T](_ items: Array[T]) -> Int
  items.length()

fn main()
  fails Bounds

  let entries = Map[String, Int]()
  discard "🐼".contains?("x")
  discard entries.contains?("x")
  discard entries.keys().contains?("x")
  discard entries.key_at(0)
  discard entries.value_at(0)
  discard [1].last_index_of(1)
  discard ["a"].starts_with?([])
  discard ["a"].ends_with?(["a"])
  discard count([1])
  mut items = [1]
  discard try items.slice(from: 0, to: 1)
  try items.insert!(0, 2)
  try items.swap!(1, 0)
  items.reverse!()
  items.rotate!(-1)
  discard try items.remove!(0)
  discard items.pop!()
  try items.truncate!(0)
  items.clear!()
"#;
    let file = app.join("src/main.panda");
    fs::write(&file, source).unwrap();
    let report = json_output(&app, &["inspect", "main", "--json"], 0);
    let calls = report["builtinCalls"].as_array().unwrap();
    let expected = [
        ("String.contains?", "String"),
        ("Map.contains?", "Map[String, Int]"),
        ("Map.keys", "Map[String, Int]"),
        ("Array.contains?", "Array[String]"),
        ("Map.key_at", "Map[String, Int]"),
        ("Map.value_at", "Map[String, Int]"),
        ("Array.last_index_of", "Array[Int]"),
        ("Array.starts_with?", "Array[String]"),
        ("Array.ends_with?", "Array[String]"),
        ("Array.slice", "Array[Int]"),
        ("Array.insert!", "Array[Int]"),
        ("Array.swap!", "Array[Int]"),
        ("Array.reverse!", "Array[Int]"),
        ("Array.rotate!", "Array[Int]"),
        ("Array.remove!", "Array[Int]"),
        ("Array.pop!", "Array[Int]"),
        ("Array.truncate!", "Array[Int]"),
        ("Array.clear!", "Array[Int]"),
    ];
    assert_eq!(calls.len(), expected.len(), "{report}");
    let mut previous = 0;
    for (call, (name, receiver)) in calls.iter().zip(expected) {
        assert_eq!(call["name"], name);
        assert_eq!(call["receiver"], receiver);
        let at = &call["location"];
        let start = at["startByte"].as_u64().unwrap() as usize;
        let end = at["endByte"].as_u64().unwrap() as usize;
        assert!(start > previous);
        previous = end;
        assert_eq!(&source[start..end], name.rsplit('.').next().unwrap());
        let catalog = json_output(&app, &["capabilities", name, "--json"], 0);
        assert_eq!(catalog["symbols"][0]["name"], name);
    }
    let memory = json_output(&app, &["inspect", "main", "--memory", "--json"], 0);
    assert_eq!(memory["builtinCalls"], report["builtinCalls"]);
    let run = panda(&app, &["run", "--profile", "memory"], 0);
    let profile = serde_json::from_slice(&run.stderr).unwrap();
    validate("memory-profile", &profile);
    for operation in [
        "slice",
        "insert!",
        "swap!",
        "reverse!",
        "rotate!",
        "remove!",
        "pop!",
        "truncate!",
        "clear!",
    ] {
        let sites = profile["sites"].as_array().unwrap();
        let site = sites.iter().find(|s| s["operation"] == operation).unwrap();
        assert_eq!(site["executions"], 1);
        let at = &site["location"];
        let start = at["startByte"].as_u64().unwrap() as usize;
        let end = at["endByte"].as_u64().unwrap() as usize;
        assert_eq!(&source[start..end], format!("items.{operation}"));
    }
    let generic = json_output(&app, &["inspect", "count", "--json"], 0);
    assert_eq!(generic["builtinCalls"][0]["receiver"], "Array[T]");
    let guidance = json_output(&app, &["inspect", "Map.keys", "--json"], 1);
    assert!(
        guidance["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("panda capabilities Map.keys")
    );

    let mut invalid = report.clone();
    invalid["builtinCalls"][0]
        .as_object_mut()
        .unwrap()
        .remove("receiver");
    assert!(!SCHEMAS["inspect"].is_valid(&invalid));
    let mut refs = json_output(&app, &["inspect", "count", "--refs", "--json"], 0);
    assert!(refs.get("builtinCalls").is_none());
    refs["builtinCalls"] = report["builtinCalls"].clone();
    assert!(!SCHEMAS["inspect"].is_valid(&refs));
    fs::write(&file, format!("{source}  discard missing\n")).unwrap();
    let mut partial = json_output(&app, &["inspect", "main", "--json"], 0);
    assert_eq!(partial["checked"], false);
    assert!(partial.get("builtinCalls").is_none());
    partial["builtinCalls"] = report["builtinCalls"].clone();
    assert!(!SCHEMAS["inspect"].is_valid(&partial));
}

#[test]
fn review_requires_evidence_for_each_decision_and_a_real_replay_to_pass() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    copy_sources(&app, &temp.0.join("approved"));
    let args = ["review", "../approved", "--json"];
    let schema = command_schema("review");
    let clean = json_output(&app, &args, 0);
    for (path, value) in [
        ("/ok", json!(false)),
        ("/baseline/testCount", json!(0)),
        (
            "/baseline/stages/test",
            json!({"status":"skipped","reason":"no tests"}),
        ),
        ("/replay/testCount", json!(0)),
        (
            "/replay",
            json!({"status":"skipped","reason":"no baseline tests"}),
        ),
        (
            "/replay",
            json!({"status":"blocked","reason":"verification failed"}),
        ),
        ("/diff/checked", json!(false)),
    ] {
        let mut invalid = clean.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(!schema.is_valid(&invalid), "{path}");
    }
    let mut invalid = clean.clone();
    invalid["ok"] = json!(false);
    invalid["status"] = json!("reviewRequired");
    assert!(!schema.is_valid(&invalid));

    panda(&app, &["pkg", "add", "csv", "--sdk"], 0);
    let changed = json_output(&app, &args, 1);
    assert_eq!(changed["status"], "reviewRequired");
    assert_eq!(changed["replay"]["status"], "passed");
    assert_eq!(changed["dependencyChanges"][0]["name"], "csv");
    assert_eq!(changed["dependencyChanges"][0]["kind"], "added");
    let mut invalid = changed.clone();
    invalid["dependencyChanges"][0]["beforeVersion"] = json!("0.1.0");
    assert!(!schema.is_valid(&invalid));
    let mut invalid = clean;
    invalid["dependencyChanges"] = changed["dependencyChanges"].clone();
    assert!(!schema.is_valid(&invalid));
    let mut invalid = changed;
    invalid.as_object_mut().unwrap().remove("reducedChecks");
    assert!(!schema.is_valid(&invalid));
}
