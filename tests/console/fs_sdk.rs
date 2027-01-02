use super::*;
use panda_lang::{Grants, native, project::capabilities};
use serde_json::json;

#[test]
fn read_bytes_supplies_binary_views_to_both_offline_encoders() {
    let work = tempfile::tempdir().unwrap();
    let app = work.path().join("app");
    panda_lang::project::create(&app, false).unwrap();
    for package in ["base64", "hex"] {
        panda_lang::project::add_sdk(&app, package, "*").unwrap();
    }
    fs::write(
        app.join("src/main.panda"),
        r#"use base64
use hex
use std.fs

fn main()
  fails base64.Error, hex.Error, fs.FileError
  uses FileSystem.Read, Console

  let data = try do fs.read_bytes("input.bin")
  do print(try hex.encode(data.view()))
  do print(try base64.encode(data.view()))
"#,
    )
    .unwrap();
    fs::write(work.path().join("input.bin"), [0xff, 0, 0x80]).unwrap();
    let program = Program::build(work, app);
    program.granted(&["--allow-read", "input.bin"], "ff0080\n/wCA\n", None);
}

const COPY: &str = r#"use std.fs

fn main()
  fails fs.FileError, Bounds
  uses FileSystem.Read, FileSystem.Write, Console

  let original = try do fs.read_bytes("数据.bin")
  mut scratch = try do fs.read_bytes("数据.bin")
  if scratch.length() > 0
    try scratch.set!(0, 42)
  do print(scratch.get(0).value_or(-1))
  do print(original.length())
  match do fs.read("数据.bin")
    Ok(_) -> do print("text")
    Err(_) -> do print("binary")
  try do fs.create("copy.bin", data: original.view())
"#;

fn reference(program: &Program) -> PathBuf {
    let source = program.work.path().join("reference.rs");
    let binary = source.with_file_name(format!("reference{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, native::emit(&check(COPY).unwrap()).unwrap()).unwrap();
    let result = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("--edition=2024")
        .arg(source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    binary
}

#[test]
fn read_bytes_round_trips_owned_storage_and_keeps_utf8_checks_on_every_backend() {
    let program = Program::new(COPY);
    let reference = reference(&program);
    let work = program.work.path();
    let input = work.join("数据.bin");
    let output = work.join("copy.bin");
    let grants = ["--allow-read", "数据.bin", "--allow-create", "copy.bin"];
    let all: Vec<_> = (0u8..=255).collect();
    for bytes in [
        &[][..],
        b"\0",
        "\u{feff}🐼\0\r\n".as_bytes(),
        &[0xff, 0x80, 0, 0xe2, 0x82],
        &all,
        &vec![0xfe; INPUT_LIMIT],
    ] {
        fs::write(&input, bytes).unwrap();
        let byte = if bytes.is_empty() { -1 } else { 42 };
        let kind = if std::str::from_utf8(bytes).is_ok() {
            "text"
        } else {
            "binary"
        };
        let expected = format!("{byte}\n{}\n{kind}\n", bytes.len());
        for mut command in program
            .grant_commands()
            .into_iter()
            .chain([Command::new(&reference)])
        {
            let out = command.current_dir(work).args(grants).output().unwrap();
            assert!(out.status.success(), "{command:?} {out:?}");
            assert!(out.stderr.is_empty(), "{command:?} {out:?}");
            assert_eq!(out.stdout, expected.as_bytes(), "{command:?}");
            assert!(
                fs::read(&output).unwrap() == bytes,
                "changed {} bytes in {command:?}",
                bytes.len()
            );
            fs::remove_file(&output).unwrap();
        }
    }
    fs::write(&input, vec![0; INPUT_LIMIT + 1]).unwrap();
    for mut command in program
        .grant_commands()
        .into_iter()
        .chain([Command::new(&reference)])
    {
        let out = command.current_dir(work).args(grants).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{command:?} {out:?}");
        assert!(
            out.stderr.ends_with(b"main failed: std.fs.FileError\n"),
            "{command:?} {out:?}"
        );
        assert!(out.stdout.is_empty() && !output.exists());
    }
}

const READ: &str = r#"use std.fs

fn main()
  fails fs.FileError
  uses FileSystem.Read

  discard try do fs.read_bytes("blob")
"#;

#[test]
fn read_bytes_requires_the_exact_regular_file_and_no_other_grant_works() {
    let program = Program::new(READ);
    let work = program.work.path();
    let path = work.join("blob");
    let grant = ["--allow-read", "blob"];
    let denied = Some("main failed: std.fs.FileError");
    program.granted(&grant, "", denied);
    fs::write(&path, [0xff]).unwrap();
    fs::write(work.join("other"), "secret").unwrap();
    for args in [
        &[][..],
        &["--allow-read", "./blob"],
        &["--allow-read", "other"],
        &["--allow-create", "blob"],
        &["--allow-list", "."],
        &["--", "--allow-read", "blob"],
    ] {
        program.granted(args, "", denied);
    }
    program.granted(&["--allow-read", "other", "--allow-read", "blob"], "", None);
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("other", &path).unwrap();
        program.granted(&grant, "", denied);
        fs::remove_file(&path).unwrap();
    }
    fs::create_dir(&path).unwrap();
    program.granted(&grant, "", denied);
}

#[test]
fn read_bytes_contract_requires_allocation_authority_and_failure_handling() {
    let catalog = capabilities(Some("std.fs.read_bytes"));
    let item = &catalog.json["symbols"][0];
    assert_eq!(item["name"], "std.fs.read_bytes");
    assert_eq!(
        item["signature"],
        "read_bytes(path: String) -> Buffer[Byte]"
    );
    assert_eq!(item["fails"], json!(["std.fs.FileError"]));
    assert_eq!(item["uses"], json!(["FileSystem.Read"]));
    assert_eq!(item["forbids"], json!([]));
    check(READ).unwrap();
    for (from, to, expected) in [
        ("FileSystem.Read", "FileSystem.Write", Code::EFFECT),
        ("  fails fs.FileError\n", "", Code::PROPAGATION),
        ("try do", "try", Code::MARKER),
        ("\"blob\"", "other_path: \"blob\"", Code::LABEL),
        ("\"blob\"", "7", Code::TYPE),
        ("\"blob\"", "", Code::ARITY),
        (
            "  uses FileSystem.Read",
            "  uses FileSystem.Read\n  forbids HeapAlloc",
            Code::ALLOCATION,
        ),
    ] {
        let e = check(&READ.replace(from, to)).unwrap_err();
        assert_eq!(e.code, expected, "{from:?} {to:?} {e:?}");
    }
}

#[test]
fn read_bytes_profile_releases_owned_storage_with_or_without_last_use() {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("input");
    fs::write(&path, [0, 0xff, 0x80]).unwrap();
    let name = path.to_str().unwrap();
    let source = READ.replace("blob", &name.replace('\\', "\\\\"));
    for optimize in [false, true] {
        let report = trace(&source, "read.panda", optimize)
            .unwrap()
            .execute_with_grants(
                io::empty(),
                io::sink(),
                Grants {
                    allow_read: [name.to_owned()].into(),
                    ..Grants::default()
                },
            )
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert!(
            report["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|site| site["operation"] == "std.fs.read_bytes"),
            "{report}"
        );
    }
}
