use super::*;

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/desktop/deepseek")
}

#[test]
fn gui_entry_uses_the_checked_in_process_driver_only_when_selected() {
    let app = sample();
    let project = Project::open(&app, Lock::Locked).unwrap();
    let ordinary = project.llvm_build(false).unwrap();
    let gui = project.llvm_build(true).unwrap();
    assert!(ordinary.contains("@p_sdk_configure"));
    assert!(!ordinary.contains("@p_window_"));
    assert!(gui.contains("@p_window_open"));
    assert!(!gui.contains("@p_sdk_configure"));
    assert!(!gui.contains("@p_sdk_standard"));
    let data = json_output(&app, &["inspect", "main", "--locked", "--json"], 0);
    let host = &data["hostRequirements"];
    assert_eq!(host["effects"], json!(["Native"]));
    let ops = host["foreignBindings"].as_array().unwrap();
    assert_eq!(ops.len(), 3);
    for (op, suffix) in ops.iter().zip(["apply", "open", "poll"]) {
        assert_eq!(op["operation"], format!("window_driver.{suffix}"));
        assert_eq!(op["symbol"], format!("panda_window_{suffix}"));
        assert_eq!(op["planSha256"], panda_lang::llvm::WINDOW_PLAN);
    }
    assert_eq!(
        host["foreignExecution"],
        json!({
            "default": {
                "mode": "processAdapter", "grantFlag": "--allow-native",
                "addressSpace": "separate", "osPermissions": "hostUser"
            },
            "gui": {
                "eligible": true, "mode": "linkedWindowDriver", "target": "native", "platform": "macos",
                "addressSpace": "shared", "osPermissions": "application", "grantFlag": null
            }
        })
    );
    let text = panda(&app, &["inspect", "main", "--locked"], 0);
    let rendered = String::from_utf8(text.stdout).unwrap();
    assert!(rendered.contains("process adapter via --allow-native"));
    assert!(rendered.contains("linked macOS window driver"));
    let helper = json_output(&app, &["inspect", "gui.run", "--locked", "--json"], 0);
    assert_eq!(
        helper["hostRequirements"]["foreignBindings"],
        host["foreignBindings"]
    );
    assert!(helper["hostRequirements"].get("foreignExecution").is_none());
    let run = panda(&app, &["run", "--locked"], 1);
    assert!(String::from_utf8_lossy(&run.stderr).contains("NativeError"));
}

fn copy_binding(temp: &Temp, package: &str) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("sdk")
        .join(package);
    let local = temp.0.join(package);
    fs::create_dir(&local).unwrap();
    for name in ["Panda.pandai", "Panda.pandao"] {
        fs::copy(source.join(name), local.join(name)).unwrap();
    }
}

#[test]
fn gui_uses_one_json_codec_across_callers_and_callees() {
    let temp = Temp::new();
    copy_binding(&temp, "window_driver");
    let app = temp.package("desktop", false);
    // The decode can use the small GUI codec in isolation. The reachable
    // encoder in caption requires both functions to share the SDK path table.
    let source = r#"use std.json
use window_driver

type Config
  pub init
  pub title: String

extend type Config as json.Decodable
  derive

fn caption(_ title: String) -> String
  fails json.EncodeError

  try json.encode([title])

fn main()
  fails NativeError, json.DecodeError, json.EncodeError
  uses Native

  let config = try json.decode[Config](json {"title": 1})
  let title = try caption(config.title)
  try do window_driver.open(
    title: title,
    host: "example.org",
    width: 640,
    height: 480,
    min_width: 320,
    min_height: 240,
  )
  let event = try do window_driver.poll()
  try do window_driver.apply(event)
"#;
    fs::write(app.join("src/main.panda"), source).unwrap();
    edit_dependency(&app, "window_driver", Some(("../window_driver", "*"))).unwrap();
    let ir = Project::open(&app, Lock::Locked)
        .unwrap()
        .llvm_build(true)
        .unwrap();
    assert!(ir.contains("@p_sdk_json("));
    assert!(ir.contains("@p_sdk_json_report("));
    assert!(!ir.contains("@p_json_"));
    assert!(!ir.contains("@p_sdk_configure"));
    assert!(!ir.contains("@p_sdk_standard"));

    #[cfg(target_os = "macos")]
    {
        // Invalid input must fail before the first window call.
        panda(
            &app,
            &[
                "build", "--target", "native", "--host", "gui", "--locked", "-o", "mixed",
            ],
            0,
        );
        let failure = std::process::Command::new(app.join("mixed"))
            .output()
            .unwrap();
        assert_eq!(failure.status.code(), Some(1));
        assert!(failure.stdout.is_empty());
        assert_eq!(
            failure.stderr,
            b"main failed: std.json.DecodeError at $.title\n"
        );
    }
}

#[test]
fn gui_target_requires_a_native_project_and_keeps_existing_output_on_error() {
    let temp = Temp::new();
    let app = temp.package("plain", false);
    fs::write(app.join("src/main.panda"), "fn main() => ()\n").unwrap();
    let file = app.join("old");
    fs::write(&file, b"preserve this").unwrap();
    let locked = fs::read(app.join("Panda.lock")).unwrap();
    for (path, target, host, code, message) in [
        (".", "wasm", "gui", 2, "requires --target native"),
        (".", "native", "serve", 2, "only --host gui"),
        ("src/main.panda", "native", "gui", 1, "requires a project"),
        (".", "native", "gui", 1, "reviewed window_driver"),
    ] {
        let output = panda(
            &app,
            &[
                "build", path, "--target", target, "--host", host, "-o", "old",
            ],
            code,
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"preserve this");
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), locked);
    }
}

const WINDOW_MAIN: &str = r#"use window_driver

fn main()
  fails NativeError
  uses Native

  try do window_driver.open(title: "Window", host: "example.org", width: 640, height: 480, min_width: 320, min_height: 240)
  let event = try do window_driver.poll()
  try do window_driver.apply(event)
"#;

#[test]
fn gui_inspection_tracks_module_links_even_when_entry_calls_are_unchanged() {
    let temp = Temp::new();
    let app = temp.package("desktop", false);
    copy_binding(&temp, "window_driver");
    fs::write(app.join("src/main.panda"), WINDOW_MAIN).unwrap();
    edit_dependency(&app, "window_driver", Some(("../window_driver", "*"))).unwrap();
    let baseline = Project::open(&app, Lock::Locked).unwrap();

    // The linker sees this helper even though main doesn't call it.
    copy_binding(&temp, "zlib");
    edit_dependency(&app, "zlib", Some(("../zlib", "*"))).unwrap();
    fs::write(
        app.join("src/optional.panda"),
        r#"use zlib

fn optional(_ input: String) -> Buffer[Byte]
  fails zlib.CompressionError

  try zlib.compress(input.bytes(), level: 1)
"#,
    )
    .unwrap();
    let project = Project::open(&app, Lock::Locked).unwrap();
    let diff = project.diff(&baseline, true).unwrap();
    schemas::validate("diff", &diff.json);
    let change = &diff.json["entryHostChange"];
    let before = &change["beforeHostRequirements"];
    let after = &change["afterHostRequirements"];
    assert_eq!(before["foreignBindings"], after["foreignBindings"]);
    assert!(after.get("nativeLibraries").is_none());
    assert_eq!(before["foreignExecution"]["gui"]["eligible"], true);
    let profile = &after["foreignExecution"]["gui"];
    assert_eq!(profile["eligible"], false);
    let reason = profile["reason"].as_str().unwrap();
    assert!(reason.contains("zlib"));
    assert!(
        project
            .llvm_build(true)
            .unwrap_err()
            .rendered
            .contains(reason)
    );
}

#[test]
fn gui_profile_checks_the_plan_and_reachable_effects_even_for_well_typed_bindings() {
    let original = include_str!("../../sdk/window_driver/Panda.pandao");
    let main = WINDOW_MAIN;
    for (plan, source, problem) in [
        (original.to_owned(), main.to_owned(), None),
        (
            format!("{original}\n"),
            main.to_owned(),
            Some("plan digest"),
        ),
        (
            original.replace("panda_window_poll", "different_poll"),
            main.to_owned(),
            Some("unexpected symbol or ABI for window_driver.poll"),
        ),
        (
            original.to_owned(),
            main.replace("uses Native", "uses Native, Console")
                .replace("  let event", "  do print(1)\n  let event"),
            Some("unsupported effect Console"),
        ),
        (
            original.to_owned(),
            main.replace(
                "  let event = try do window_driver.poll()",
                "  let event = \"home\"",
            ),
            Some("missing binding window_driver.poll"),
        ),
    ] {
        let temp = Temp::new();
        fs::write(temp.0.join("plan.pandao"), plan).unwrap();
        panda(
            &temp.0,
            &["pkg", "bind", "plan.pandao", "-o", "window_driver"],
            0,
        );
        let app = temp.package("desktop", false);
        fs::write(app.join("src/main.panda"), source).unwrap();
        edit_dependency(&app, "window_driver", Some(("../window_driver", "*"))).unwrap();
        let project = Project::open(&app, Lock::Locked).unwrap();
        project.llvm_build(false).unwrap();
        let gui = project.llvm_build(true);

        let inspection = json_output(&app, &["inspect", "main", "--locked", "--json"], 0);
        let profile = &inspection["hostRequirements"]["foreignExecution"]["gui"];
        assert_eq!(profile["eligible"], problem.is_none(), "{inspection}");
        if let Some(message) = problem {
            let reason = profile["reason"].as_str().unwrap();
            assert!(reason.contains(message), "{reason}");
            let error = gui.unwrap_err();
            assert!(error.rendered.contains(reason), "{error}");
            assert!(error.rendered.contains(message), "{error}");
            assert!(error.rendered.contains("panda inspect main"), "{error}");
        } else {
            gui.unwrap();
        }
    }
}
