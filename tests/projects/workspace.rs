use super::*;

fn copy_sample(dir: &Path) {
    for name in ["calibration", "report"] {
        let package = Path::new("examples/0.4").join(name);
        let copy = dir.join(name);
        fs::create_dir_all(copy.join("src")).unwrap();
        for file in ["Panda.toml", "Panda.lock"] {
            fs::copy(package.join(file), copy.join(file)).unwrap();
        }
        for file in fs::read_dir(package.join("src")).unwrap() {
            let path = file.unwrap().path();
            fs::copy(&path, copy.join("src").join(path.file_name().unwrap())).unwrap();
        }
    }
}

#[test]
fn example_relocates_with_unchanged_locks_and_recovers_in_all_hosts() {
    let temp = Temp::new();
    let here = temp.0.join("first");
    let there = temp.0.join("second");
    let mut bytes = vec![];
    for dir in [&here, &there] {
        copy_sample(dir);
        for name in ["report", "calibration"] {
            let package = dir.join(name);
            panda(&package, &["fmt", "--check"], 0);
            panda(&package, &["check", "--locked"], 0);
            let tests = json_output(&package, &["test", "--locked", "--json"], 0);
            assert_eq!(tests["tests"].as_array().unwrap().len(), 2);
        }
        let report = dir.join("report");
        panda(&report, &["build", "--locked"], 0);
        let path = report.join("target/report.wasm");
        bytes.push(fs::read(&path).unwrap());
    }
    assert_eq!(bytes[0], bytes[1]);
    let report = here.join("report");
    let expected = b"42\n1\n-2\n7\n9223372036854775807\n-1\n-5\n";
    let wasm = panda(&report, &["run", "--locked", "--profile", "memory"], 0);
    assert_eq!(wasm.stdout, expected);
    let counters: Value = serde_json::from_slice(&wasm.stderr).unwrap();
    assert_eq!(counters["memory"]["liveBlocks"], 0);
    assert_eq!(counters["memory"]["copiedBytes"], 32);
    let site = &counters["sites"][0];
    assert_eq!(site["operation"], "set!");
    assert_eq!(site["executions"], 3);
    assert_eq!(site["copiedBytes"], 32);
    let loc = &site["location"];
    let path = report.join(loc["file"].as_str().unwrap());
    assert!(path.ends_with("src/batch.panda"));
    let source = fs::read_to_string(path).unwrap();
    assert_eq!(
        &source[loc["startByte"].as_u64().unwrap() as usize
            ..loc["endByte"].as_u64().unwrap() as usize],
        "readings.set!"
    );
    let node = Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(report.join("target/report.wasm"))
        .output()
        .unwrap();
    assert!(node.status.success(), "{node:?}");
    assert_eq!(node.stdout, expected);
    panda(&report, &["build", "--target", "native", "--locked"], 0);
    let native = Command::new(
        report
            .join("target/report")
            .with_extension(std::env::consts::EXE_EXTENSION),
    )
    .output()
    .unwrap();
    assert!(native.status.success(), "{native:?}");
    assert_eq!(native.stdout, expected);
}

#[test]
fn dependency_contract_changes_report_transitive_application_impact_without_relocking() {
    let temp = Temp::new();
    copy_sample(&temp.0);
    copy_sample(&temp.0.join("before"));
    let report = temp.0.join("report");
    let sensor = temp.0.join("calibration/src/sensor.panda");
    let lock = report.join("Panda.lock");
    let original = fs::read(&lock).unwrap();
    fs::write(
        &sensor,
        fs::read_to_string(&sensor)
            .unwrap()
            .replace("calibrate(raw: Int)", "calibrate(mut raw: Int)"),
    )
    .unwrap();
    panda(&report, &["build", "--locked"], 1);
    let args = [
        "diff",
        "--contracts",
        "--against",
        "../before/report",
        "--json",
    ];
    let diff = json_output(&report, &args, 0);
    let change = &diff["changes"][0];
    assert_eq!(change["name"], "calibration.sensor.calibrate");
    for id in [
        "report.batch.normalize",
        "report.display.show",
        "report.main.<script>",
    ] {
        assert!(change["affected"].as_array().unwrap().contains(&json!(id)));
    }
    let refs = json_output(&report, &["callers", "calibrate", "--json"], 0);
    assert!(
        refs["references"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["from"] == "report.batch.normalize")
    );
    assert_eq!(fs::read(&lock).unwrap(), original);
    panda(&report, &["fix", "--safe"], 1);
    assert_eq!(fs::read(&lock).unwrap(), original);
}
