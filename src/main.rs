#![forbid(unsafe_code)]

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{self, Command, ExitCode, Stdio},
};

const HELP: &str = "Panda compiler

Usage:
  panda check [--json] <file.panda>
  panda build <file.panda> [-o <output>] [--target wasm|native]
  panda run [--profile memory [--no-last-use]] <file.panda>

By default, build writes a .wasm file next to the source.
Native builds require rustc on PATH and use the host platform.
Use -- before a filename that starts with a dash.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    CheckJson,
    Build,
    Run,
    ProfileMemory,
}

struct Request {
    action: Action,
    input: PathBuf,
    output: Option<PathBuf>,
    last_use: bool,
    native: bool,
}

fn parse_args() -> Result<Option<Request>, String> {
    let mut args = env::args_os().skip(1);
    let command = args.next().ok_or("missing command")?;
    let mut action = match command.to_str() {
        Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            return Ok(None);
        }
        Some("--version" | "-V") => {
            println!("panda {}", env!("CARGO_PKG_VERSION"));
            return Ok(None);
        }
        Some("check") => Action::Check,
        Some("build") => Action::Build,
        Some("run") => Action::Run,
        _ => return Err(format!("unknown command '{}'", command.to_string_lossy())),
    };
    let mut input = None;
    let mut output = None;
    let mut last_use = true;
    let mut target = None;
    let mut options = true;
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && (arg == "--help" || arg == "-h") {
            println!("{HELP}");
            return Ok(None);
        } else if options && action == Action::Run && arg == "--profile" {
            if args.next().as_deref() != Some("memory".as_ref()) {
                return Err("expected --profile memory".into());
            }
            action = Action::ProfileMemory;
        } else if options && action == Action::ProfileMemory && arg == "--no-last-use" && last_use {
            last_use = false;
        } else if options && action == Action::Check && arg == "--json" {
            action = Action::CheckJson;
        } else if options && action == Action::Build && arg == "-o" {
            if output.is_some() {
                return Err("duplicate -o".into());
            }
            output = Some(PathBuf::from(
                args.next().ok_or("missing output path after -o")?,
            ));
        } else if options && action == Action::Build && arg == "--target" {
            if target.is_some() {
                return Err("duplicate --target".into());
            }
            target = match args.next().as_deref().and_then(|t| t.to_str()) {
                Some("wasm") => Some(false),
                Some("native") => Some(true),
                _ => return Err("expected --target wasm or --target native".into()),
            };
        } else if options && arg.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option '{}'", arg.to_string_lossy()));
        } else if input.replace(PathBuf::from(arg)).is_some() {
            return Err("expected just one source file".into());
        }
    }
    Ok(Some(Request {
        action,
        input: input.ok_or("missing source file")?,
        output,
        last_use,
        native: target.unwrap_or(false),
    }))
}

// Write only after validation. Rename in the same directory to preserve any
// existing module on a failed write and avoid truncating hard-linked files.
fn validate_output(input: &Path, output: &Path) -> io::Result<()> {
    if let Ok(meta) = output.symlink_metadata()
        && (!meta.is_file() || output.canonicalize()? == input.canonicalize()?)
    {
        return Err(io::Error::other(
            "output must be a regular file distinct from the source",
        ));
    }
    Ok(())
}

fn write_module(input: &Path, output: &Path, bytes: &[u8]) -> io::Result<()> {
    validate_output(input, output)?;
    let temp = output.with_file_name(format!(".panda-{}.tmp", process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(bytes).and_then(|()| {
        drop(file);
        fs::rename(&temp, output)
    });
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

// Feed only the generated translation unit to rustc and install the
// executable in one rename. Do not create the destination on tool failure.
fn write_native(input: &Path, output: &Path, unit: &str) -> io::Result<()> {
    validate_output(input, output)?;
    let directory = output.with_file_name(format!(".panda-native-{}", process::id()));
    fs::create_dir(&directory)?;
    let result = (|| {
        let binary = directory
            .canonicalize()?
            .join(format!("program{}", env::consts::EXE_SUFFIX));
        let mut child = Command::new("rustc")
            .args([
                "--edition=2021",
                "--crate-name",
                "panda_program",
                "-C",
                "opt-level=2",
                "-C",
                "panic=abort",
                "-o",
            ])
            .arg(&binary)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                io::Error::other(format!("cannot start rustc for native build: {err}"))
            })?;
        let sent = child.stdin.take().unwrap().write_all(unit.as_bytes());
        let out = child.wait_with_output()?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(io::Error::other(format!(
                "native build failed: {}",
                stderr.trim()
            )));
        }
        sent?;
        fs::rename(binary, output)
    })();
    let _ = fs::remove_dir_all(directory);
    result
}

fn check_json(input: &Path) -> ExitCode {
    use panda_lang::Diagnostic;
    use serde_json::json;
    let checked = fs::read(input)
        .map_err(|err| Diagnostic::input(0, err.to_string()))
        .and_then(|bytes| {
            let source = std::str::from_utf8(&bytes)
                .map_err(|e| Diagnostic::input(e.valid_up_to(), "expected UTF-8 source"))?;
            panda_lang::check(source).map(|_| ())
        });
    let diagnostics: Vec<_> = checked
        .as_ref()
        .err()
        .map(|e| e.json(&input.to_string_lossy()))
        .into_iter()
        .collect();
    let report = json!({"version":1, "ok":checked.is_ok(), "diagnostics":diagnostics});
    if writeln!(io::stdout().lock(), "{report}").is_err() || checked.is_err() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn perform(request: Request) -> Result<(), String> {
    let Request {
        action,
        input,
        output,
        last_use,
        native,
    } = request;
    let path = input.to_string_lossy();
    let source = fs::read_to_string(&input).map_err(|e| format!("{path}: {e}"))?;
    let render = |e: panda_lang::Diagnostic| e.render(&path, &source);
    if action == Action::Check {
        panda_lang::check(&source).map_err(render)?;
        return Ok(());
    }
    if native {
        let checked = panda_lang::check(&source).map_err(render)?;
        let unit = panda_lang::native::emit(&checked);
        let output = output.unwrap_or_else(|| input.with_extension(env::consts::EXE_EXTENSION));
        return write_native(&input, &output, &unit)
            .map_err(|e| format!("{}: {e}", output.display()));
    }
    let profile = action == Action::ProfileMemory;
    let bytes = panda_lang::compile_configured(&source, profile, last_use).map_err(render)?;
    if profile {
        let memory = panda_lang::execute_profiled(&bytes, io::stdout().lock())
            .map_err(|e| format!("{path}: Wasm execution failed: {e}"))?;
        let report = serde_json::json!({"version":1,"memory":memory,"lastUse":last_use});
        return writeln!(io::stderr().lock(), "{report}").map_err(|e| e.to_string());
    }
    if action == Action::Build {
        let output = output.unwrap_or_else(|| input.with_extension("wasm"));
        write_module(&input, &output, &bytes).map_err(|e| format!("{}: {e}", output.display()))
    } else {
        panda_lang::execute(&bytes, io::stdout().lock())
            .map_err(|e| format!("{path}: Wasm execution failed: {e}"))
    }
}

fn main() -> ExitCode {
    match parse_args() {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(request)) if request.action == Action::CheckJson => check_json(&request.input),
        Ok(Some(request)) => match perform(request) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{}", error.trim_end());
                ExitCode::FAILURE
            }
        },
        Err(message) => {
            eprintln!("panda: {message}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}
