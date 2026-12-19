//! Command-line grammar. File arguments retain their native OS encoding.
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

pub const HELP: &str = "Panda compiler

Usage:
  panda new <directory> [--lib]
  panda check [--json] [<file.panda>|<directory>]
  panda build [<file.panda>|<directory>] [-o <output>] [--target wasm|native]
  panda run [--profile memory [--no-last-use]] [<file.panda>|<directory>]
  panda test [--json] [<directory>]
  panda lint [--deny-warnings] [--json] [<directory>]
  panda fmt [--check] [--json] [<file.panda>|<directory>]
  panda fix --safe [--check] [--json] [<file.panda>|<directory>]
  panda doc [--json] [-o <output>] [<directory>]
  panda inspect <symbol> [--memory] [--json] [--project <directory>]
  panda refs|callers|impact <symbol> [--json] [--project <directory>]
  panda diff --contracts|--effects --against <baseline> [--json] [<directory>]
  panda add <name> --path <relative-path> [--version <requirement>]
  panda remove <name>
  panda lock [<directory>]

Omit the input in a project with Panda.toml. Use --locked on check, build,
run, test, lint, doc or a query to require the exact Panda.lock.
A file builds next to its source. A project builds under target/.
Native builds require rustc on PATH and use the host platform.
Use -- before a filename that starts with a dash.";

pub enum Action {
    New {
        library: bool,
    },
    Add {
        path: String,
        version: String,
    },
    Remove,
    Lock,
    Check,
    Build {
        native: bool,
        output: Option<PathBuf>,
    },
    Run {
        profile: bool,
        last_use: bool,
    },
    Test,
    Lint {
        deny: bool,
    },
    Doc {
        output: Option<PathBuf>,
    },
    Query {
        kind: panda_lang::project::Query,
        symbol: String,
    },
    Diff {
        baseline: PathBuf,
        effects_only: bool,
    },
    Edit {
        mode: panda_lang::project::EditMode,
        preview: bool,
    },
}

pub struct Request {
    pub action: Action,
    pub input: PathBuf,
    pub locked: bool,
    pub json: bool,
}

fn text(s: OsString) -> Result<String, String> {
    s.into_string()
        .map_err(|_| "expected a UTF-8 option or name".into())
}

pub fn parse_args() -> Result<Option<Request>, String> {
    let mut args = env::args_os().skip(1);
    let command = text(args.next().ok_or("missing command")?)?;
    match command.as_str() {
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            return Ok(None);
        }
        "--version" | "-V" => {
            println!("panda {}", env!("CARGO_PKG_VERSION"));
            return Ok(None);
        }
        _ => {}
    }
    let mut flags = BTreeSet::new();
    let mut values = BTreeMap::new();
    let mut input = None;
    let mut options = true;
    while let Some(arg) = args.next() {
        if options && arg == "--" {
            options = false;
        } else if options && (arg == "-h" || arg == "--help") {
            println!("{HELP}");
            return Ok(None);
        } else if options && arg.to_string_lossy().starts_with('-') {
            let key = text(arg)?;
            let duplicate = if matches!(
                key.as_str(),
                "-o" | "--target"
                    | "--profile"
                    | "--path"
                    | "--version"
                    | "--against"
                    | "--project"
            ) {
                let value = args.next().ok_or_else(|| {
                    if key == "-o" {
                        "missing output path after -o".to_owned()
                    } else {
                        format!("missing value for {key}")
                    }
                })?;
                values.insert(key.clone(), value).is_some()
            } else {
                !flags.insert(key.clone())
            };
            if duplicate {
                return Err(format!("duplicate {key}"));
            }
        } else if input.replace(PathBuf::from(arg)).is_some() {
            return Err("expected just one source file, directory or name".into());
        }
    }
    let mut json = false;
    let mut locked = false;
    let action = match command.as_str() {
        "new" => Action::New {
            library: flags.remove("--lib"),
        },
        "add" => Action::Add {
            path: text(values.remove("--path").ok_or("missing --path")?)?,
            version: text(values.remove("--version").unwrap_or_else(|| "*".into()))?,
        },
        "remove" => Action::Remove,
        "lock" => Action::Lock,
        "check" => {
            json = flags.remove("--json");
            Action::Check
        }
        "test" => {
            json = flags.remove("--json");
            Action::Test
        }
        "lint" => {
            json = flags.remove("--json");
            Action::Lint {
                deny: flags.remove("--deny-warnings"),
            }
        }
        "doc" => {
            json = flags.remove("--json");
            Action::Doc {
                output: values.remove("-o").map(PathBuf::from),
            }
        }
        "inspect" | "refs" | "callers" | "impact" => {
            use panda_lang::project::Query;
            json = flags.remove("--json");
            let kind = match command.as_str() {
                "refs" => Query::Refs,
                "callers" => Query::Callers,
                "impact" => Query::Impact,
                _ if flags.remove("--memory") => Query::Memory,
                _ => Query::Inspect,
            };
            let symbol = text(input.take().ok_or("missing symbol")?.into_os_string())?;
            input = values.remove("--project").map(PathBuf::from);
            Action::Query { kind, symbol }
        }
        "diff" => {
            json = flags.remove("--json");
            let effects_only = flags.remove("--effects");
            if flags.remove("--contracts") == effects_only {
                return Err("choose --contracts or --effects".into());
            }
            Action::Diff {
                baseline: values
                    .remove("--against")
                    .ok_or("expected --against <baseline>")?
                    .into(),
                effects_only,
            }
        }
        "fix" | "fmt" => {
            use panda_lang::project::EditMode;
            json = flags.remove("--json");
            let mode = if command == "fmt" {
                EditMode::Format
            } else if flags.remove("--safe") {
                EditMode::Safe
            } else {
                return Err("fix requires --safe".into());
            };
            Action::Edit {
                mode,
                preview: flags.remove("--check"),
            }
        }
        "build" => {
            let native = match values.remove("--target").as_deref() {
                None => false,
                Some(t) if t == "wasm" => false,
                Some(t) if t == "native" => true,
                _ => return Err("expected --target wasm or --target native".into()),
            };
            Action::Build {
                native,
                output: values.remove("-o").map(PathBuf::from),
            }
        }
        "run" => {
            let profile = match values.remove("--profile").as_deref() {
                None => false,
                Some(p) if p == "memory" => true,
                _ => return Err("expected --profile memory".into()),
            };
            Action::Run {
                profile,
                last_use: !profile || !flags.remove("--no-last-use"),
            }
        }
        _ => return Err(format!("unknown command '{command}'")),
    };
    if matches!(
        action,
        Action::Check
            | Action::Test
            | Action::Lint { .. }
            | Action::Build { .. }
            | Action::Run { .. }
            | Action::Doc { .. }
            | Action::Query { .. }
            | Action::Diff { .. }
    ) {
        locked = flags.remove("--locked");
    }
    if let Some(option) = flags.iter().chain(values.keys()).next() {
        return Err(format!("unknown option '{option}' for {command}"));
    }
    let input = match action {
        Action::New { .. } => input.ok_or("missing project directory")?,
        Action::Add { .. } | Action::Remove => input.ok_or("missing package name")?,
        _ => match input {
            Some(path) => path,
            None if Path::new("Panda.toml").is_file() => PathBuf::from("."),
            None => return Err("missing source file or project directory".into()),
        },
    };
    if locked && input.is_file() {
        return Err("--locked requires a project directory".into());
    }
    Ok(Some(Request {
        action,
        input,
        locked,
        json,
    }))
}
