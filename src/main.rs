#![forbid(unsafe_code)]

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{self, ExitCode},
};

const HELP: &str = "Panda compiler

Usage:
  panda check <file.panda>
  panda build <file.panda> [-o <file.wasm>] [--target wasm]
  panda run <file.panda>

By default, build writes a .wasm file next to the source.
Use -- before a filename that starts with a dash.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Build,
    Run,
}

struct Request {
    action: Action,
    input: PathBuf,
    output: Option<PathBuf>,
}

fn parse_args() -> Result<Option<Request>, String> {
    let mut args = env::args_os().skip(1);
    let command = args.next().ok_or("missing command")?;
    let action = match command.to_str() {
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
    let mut target = false;
    let mut options = true;
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && (arg == "--help" || arg == "-h") {
            println!("{HELP}");
            return Ok(None);
        } else if options && action == Action::Build && arg == "-o" {
            if output.is_some() {
                return Err("duplicate -o".into());
            }
            output = Some(PathBuf::from(
                args.next().ok_or("missing output path after -o")?,
            ));
        } else if options && action == Action::Build && arg == "--target" {
            if target {
                return Err("duplicate --target".into());
            }
            if args.next().as_deref() != Some("wasm".as_ref()) {
                return Err("expected --target wasm".into());
            }
            target = true;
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
    }))
}

// Write only after validation. Rename in the same directory to preserve any
// existing module on a failed write and avoid truncating hard-linked files.
fn write_module(input: &Path, output: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Ok(meta) = output.symlink_metadata()
        && (!meta.is_file() || output.canonicalize()? == input.canonicalize()?)
    {
        return Err(io::Error::other(
            "output must be a regular file distinct from the source",
        ));
    }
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

fn perform(request: Request) -> Result<(), String> {
    let Request {
        action,
        input,
        output,
    } = request;
    let path = input.to_string_lossy();
    let source = fs::read_to_string(&input).map_err(|e| format!("{path}: {e}"))?;
    let render = |e: panda_lang::Diagnostic| e.render(&path, &source);
    if action == Action::Check {
        panda_lang::check(&source).map_err(render)?;
        return Ok(());
    }
    let bytes = panda_lang::compile(&source).map_err(render)?;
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
