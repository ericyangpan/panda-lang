//! Command-line grammar. File arguments retain their native OS encoding.
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

pub const HELP: &str = "Panda compiler

Usage: panda <command> [options]

Development
  init       Initialize a package in a new or existing directory
  build      Build a WebAssembly module or native executable
  batch      Run isolated input lines concurrently in order
  run        Execute the program
  serve      Listen for local HTTP requests

Quality
  fmt        Format source layout
  lint       Check layout, names, imports and permissions
  check      Check language rules and contracts
  fix        Apply verified repairs
  test       Run the package tests
  verify     Check, lint and test a locked project
  verify-docs  Run the trusted website and editor integration checks

Project
  pkg        Manage dependencies, lockfiles, packages and generated source
  doc        Generate public API documentation

Analysis
  lsp        Serve editor requests over standard input and output
  capabilities  List contracts or find calls by short name with --find
  inspect    Inspect a symbol, its uses or its storage operations
  diff       Compare public contracts with a baseline
  review     Verify a locked change against a baseline and its tests

Use 'panda help <command>' for usage. Omit the input inside a project.
Use -- before a positional filename starting with a dash. For option values, use ./-name.
Use --version for the compiler version.";

fn help(command: &str) -> Result<(), String> {
    let usage = match command {
        "init" => {
            "init [<directory>] [--name <package>] [--lib]\nUse --name for an ASCII snake_case package name. The application keeps the directory name."
        }
        "build" => {
            "build [<file.panda>|<directory>] [-o <output>] [--target wasm|native] [--optimize size|balanced|speed] [--emit llvm-ir] [--host gui] [--locked]\nBuilds default to WebAssembly. Native builds use LLVM.\nNative executables default to balanced optimization. Choose size for compact code or speed for throughput.\n--emit llvm-ir requires --target native and -o. It writes IR before optimization.\n--host gui requires --target native and a project. GUI executables require macOS."
        }
        "serve" => {
            "serve [<file.panda>|<directory>] --listen <loopback-ip:port> [--workers <1..32>] [--max-requests <count>] [--locked]\nRun main in a fresh Http context per request. Use port zero to allocate a local port."
        }
        "batch" => {
            "batch [<file.panda>|<directory>] [--workers <1..32>] [--locked]\nRun main once per UTF-8 input line. Publish ordered stdout if every invocation succeeds."
        }
        "run" => {
            "run [<file.panda>|<directory>] [--allow-read <path>]... [--allow-create <path>] [--allow-list <path>] [--allow-env <name>] [--allow-clock] [--allow-http <url> | --mock-network <response>] [--allow-native <adapter>] [--profile memory [--no-last-use]] [--locked] [-- <arguments>...]"
        }
        "fmt" => {
            "fmt [<file.panda>|<directory>] [--dry-run] [--json]\nApply layout only. Use --dry-run to preview changes."
        }
        "lint" => {
            "lint [<file.panda>|<directory>] [--locked] [--json]\nCheck source conventions. If semantic rules are blocked, run 'panda check'."
        }
        "check" => "check [<file.panda>|<directory>] [--locked] [--json]",
        "fix" => {
            "fix [<file.panda>|<directory>] [--dry-run] [--json]\nFormat sources and remove unused imports and redundant pure-call markers.\nUse --dry-run to preview changes."
        }
        "test" => "test [<directory>] [--locked] [--seed <u64> | --replay <name=values>] [--json]",
        "verify-docs" => {
            "verify-docs [<website>] [--sync]\nRun the trusted Panda website's Node.js verification script with this compiler. Defaults to the current directory. --sync also refreshes generated artifacts."
        }
        "verify" => {
            "verify [<directory>] [--host batch|serve] [--json]\nRequires an exact Panda.lock. Check a worker entry without running main. Never updates project files."
        }
        "pkg" => {
            "pkg add <name> --path <relative-path> [--version <requirement>]
       panda pkg add <name> --sdk [--version <requirement>]
       panda pkg add <name> --git <repository> --rev <commit> [--version <requirement>]
       panda pkg update <name> --rev <commit>
       panda pkg fetch [<directory>] [--locked]
       panda pkg remove <name>
       panda pkg lock [<directory>]
       panda pkg pack [--source] [<directory>] -o <new-directory>
       panda pkg bind <plan.pandao> -o <new-directory>
       panda pkg generate [<directory>] --input <filename> [--json]"
        }
        "pkg add" => {
            "pkg add <name> (--path <relative-path> | --sdk | --git <repository> --rev <commit>) [--version <requirement>]\n--sdk installs a bundled package (base64, csv, hex, url) offline in vendor/<name>.\nGit requires a full lowercase commit ID and an HTTPS URL or relative repository directory."
        }
        "pkg update" => {
            "pkg update <name> --rev <commit>\nReplace one Git pin and check the resulting graph."
        }
        "pkg fetch" => {
            "pkg fetch [<directory>] [--locked]\nFetch missing Git dependencies named by this manifest. Use --locked to require the recorded pins."
        }
        "pkg remove" => "pkg remove <name>",
        "pkg lock" => "pkg lock [<directory>]",
        "pkg bind" => {
            "pkg bind <plan.pandao> -o <new-directory>\nValidate a C binding and emit the package and adapter source."
        }
        "pkg pack" => {
            "pkg pack [--source] [<directory>] -o <new-directory>\nRequires an exact Panda.lock. Write a library pair, or a relocatable project with --source."
        }
        "pkg generate" => {
            "pkg generate [<directory>] --input <filename> [--json]\nRun generate.panda against one project-root file and check src/generated.panda. Requires an exact Panda.lock."
        }
        "doc" => "doc [<directory>] [-o <output>] [--locked] [--json]",
        "lsp" => {
            "lsp [--stdio]\nStart the Panda language server using Language Server Protocol framing."
        }
        "capabilities" => {
            "capabilities [<name> | --find <short-name>] [--json]\nList prelude capabilities and standard modules, filtered by exact name or namespace.\n--find matches a full function or method name without its module or receiver, ignoring ASCII case. Keep suffixes, e.g. 'sorted?' or 'set!'."
        }
        "inspect" => {
            "inspect <symbol> [--refs|--callers|--impact|--memory] [--project <directory>] [--locked] [--json]"
        }
        "review" => {
            "review <baseline> [--project <directory>] [--protect <symbol>]... [--json]\nCompare two locked projects and replay baseline tests. Exit 0 only for a checked change with no review findings."
        }
        "diff" => "diff <baseline> [--effects] [--project <directory>] [--locked] [--json]",
        _ => return Err(format!("unknown command '{command}'")),
    };
    println!("Usage: panda {usage}");
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildTarget {
    Wasm,
    Native { gui: bool, emit: NativeOutput },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NativeOutput {
    Executable(Optimization),
    LlvmIr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Optimization {
    Size,
    #[default]
    Balanced,
    Speed,
}

pub enum CapabilityQuery {
    Catalog(Option<String>),
    Find(String),
}

pub enum Action {
    Init {
        library: bool,
        name: Option<String>,
    },
    Fetch,
    Update {
        rev: String,
    },
    AddGit {
        git: String,
        rev: String,
        version: String,
    },
    Add {
        path: String,
        version: String,
    },
    AddSdk {
        version: String,
    },
    Remove,
    Lock,
    Bind {
        output: PathBuf,
    },
    Pack {
        source: bool,
        output: PathBuf,
    },
    Lsp,
    Capabilities(CapabilityQuery),
    Check,
    Generate {
        filename: String,
    },
    Build {
        target: BuildTarget,
        output: Option<PathBuf>,
    },
    Serve {
        workers: usize,
        listen: std::net::SocketAddr,
        max_requests: Option<usize>,
    },
    Batch {
        workers: usize,
    },
    Run {
        grants: panda_lang::Grants,
        profile: bool,
        last_use: bool,
    },
    Test(panda_lang::project::TestMode),
    Verify(Option<panda_lang::project::WorkerHost>),
    VerifyDocs {
        sync: bool,
    },
    Lint,
    Doc {
        output: Option<PathBuf>,
    },
    Query {
        kind: panda_lang::project::Query,
        symbol: String,
    },
    Review {
        baseline: PathBuf,
        protected: BTreeSet<String>,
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

fn worker_count(arg: Option<OsString>) -> Result<usize, String> {
    match arg {
        None => Ok(std::thread::available_parallelism().map_or(1, |n| n.get().min(8))),
        Some(arg) => text(arg)?
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=32).contains(n))
            .ok_or_else(|| "expected --workers from 1 through 32".into()),
    }
}

pub fn parse_args() -> Result<Option<Request>, String> {
    let mut args = env::args_os().skip(1);
    let mut command = text(args.next().ok_or("missing command")?)?;
    let requested_help = command == "help";
    if requested_help && let Some(topic) = args.next() {
        command = text(topic)?;
    }
    if command == "pkg" {
        match args.next() {
            Some(sub) if sub == "--help" || sub == "-h" => {
                help("pkg")?;
                return Ok(None);
            }
            Some(sub) => command = format!("pkg {}", text(sub)?),
            None if requested_help => {}
            None => {
                return Err(
                    "expected pkg add, update, fetch, remove, lock, pack, bind or generate".into(),
                );
            }
        }
    }
    if requested_help && command != "help" {
        help(&command)?;
        return Ok(None);
    }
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
    let mut allow_read = BTreeSet::new();
    let mut protected = BTreeSet::new();
    let mut input = None;
    let mut options = true;
    let mut arguments = vec![];
    while let Some(arg) = args.next() {
        if options && arg == "--" && command == "run" && input.is_some() {
            arguments = args.map(text).collect::<Result<Vec<_>, _>>()?;
            break;
        } else if options && arg == "--" {
            options = false;
        } else if options && (arg == "-h" || arg == "--help") {
            help(&command)?;
            return Ok(None);
        } else if options && arg.as_encoded_bytes().starts_with(b"-") {
            let key = text(arg)?;
            let duplicate = if matches!(
                key.as_str(),
                "-o" | "--name"
                    | "--listen"
                    | "--max-requests"
                    | "--workers"
                    | "--target"
                    | "--optimize"
                    | "--emit"
                    | "--host"
                    | "--allow-env"
                    | "--allow-list"
                    | "--allow-read"
                    | "--allow-create"
                    | "--input"
                    | "--allow-native"
                    | "--allow-http"
                    | "--mock-network"
                    | "--profile"
                    | "--path"
                    | "--git"
                    | "--rev"
                    | "--version"
                    | "--project"
                    | "--protect"
                    | "--seed"
                    | "--replay"
            ) || (command == "capabilities" && key == "--find")
            {
                let value = args
                    .next()
                    .filter(|v| !v.is_empty() && !v.as_encoded_bytes().starts_with(b"-"))
                    .ok_or_else(|| {
                        if key == "-o" {
                            "missing output path after -o".to_owned()
                        } else {
                            format!("missing value for {key}")
                        }
                    })?;
                if command == "run" && key == "--allow-read" {
                    !allow_read.insert(text(value)?)
                } else if command == "review" && key == "--protect" {
                    !protected.insert(text(value)?)
                } else {
                    values.insert(key.clone(), value).is_some()
                }
            } else if command == "build" && key != "--locked" {
                return Err(format!("unknown option '{key}' for {command}"));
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
        "init" => Action::Init {
            library: flags.remove("--lib"),
            name: values.remove("--name").map(text).transpose()?,
        },
        "pkg add" => {
            let version = text(values.remove("--version").unwrap_or_else(|| "*".into()))?;
            match (
                values.remove("--path"),
                values.remove("--git"),
                values.remove("--rev"),
                flags.remove("--sdk"),
            ) {
                (Some(path), None, None, false) => Action::Add {
                    path: text(path)?,
                    version,
                },
                (None, Some(git), Some(rev), false) => Action::AddGit {
                    git: text(git)?,
                    rev: text(rev)?,
                    version,
                },
                (None, None, None, true) => Action::AddSdk { version },
                _ => return Err("expected --path, --sdk, or both --git and --rev".into()),
            }
        }
        "pkg update" => Action::Update {
            rev: text(values.remove("--rev").ok_or("missing --rev")?)?,
        },
        "pkg fetch" => Action::Fetch,
        "pkg remove" => Action::Remove,
        "pkg lock" => Action::Lock,
        "pkg bind" => Action::Bind {
            output: values
                .remove("-o")
                .ok_or("missing -o <new-directory>")?
                .into(),
        },
        "pkg pack" => Action::Pack {
            source: flags.remove("--source"),
            output: values
                .remove("-o")
                .ok_or("missing -o <new-directory>")?
                .into(),
        },
        "pkg generate" => {
            json = flags.remove("--json");
            Action::Generate {
                filename: text(
                    values
                        .remove("--input")
                        .ok_or("missing --input <filename>")?,
                )?,
            }
        }
        "lsp" => {
            if input.is_some() {
                return Err("lsp accepts no path".into());
            }
            flags.remove("--stdio");
            Action::Lsp
        }
        "capabilities" => {
            json = flags.remove("--json");
            let filter = input.take().map(|p| text(p.into_os_string())).transpose()?;
            Action::Capabilities(match values.remove("--find") {
                Some(_) if filter.is_some() => {
                    return Err("choose either a capability name or --find <short-name>".into());
                }
                Some(name) => CapabilityQuery::Find(text(name)?),
                None => CapabilityQuery::Catalog(filter),
            })
        }
        "check" => {
            json = flags.remove("--json");
            Action::Check
        }
        "test" => {
            json = flags.remove("--json");
            use panda_lang::project::TestMode;
            Action::Test(match (values.remove("--seed"), values.remove("--replay")) {
                (Some(_), Some(_)) => return Err("select either --seed or --replay".into()),
                (Some(seed), None) => TestMode::Generate(
                    text(seed)?
                        .parse()
                        .map_err(|_| "expected an unsigned 64-bit seed")?,
                ),
                (None, Some(token)) => TestMode::Replay(text(token)?),
                _ => TestMode::default(),
            })
        }
        "verify-docs" => Action::VerifyDocs {
            sync: flags.remove("--sync"),
        },
        "verify" => {
            use panda_lang::project::WorkerHost;
            json = flags.remove("--json");
            Action::Verify(
                match values.remove("--host").map(text).transpose()?.as_deref() {
                    None => None,
                    Some("batch") => Some(WorkerHost::Batch),
                    Some("serve") => Some(WorkerHost::Serve),
                    Some(_) => return Err("expected --host batch or serve".into()),
                },
            )
        }
        "lint" => {
            json = flags.remove("--json");
            Action::Lint
        }
        "doc" => {
            json = flags.remove("--json");
            Action::Doc {
                output: values.remove("-o").map(PathBuf::from),
            }
        }
        "inspect" => {
            use panda_lang::project::Query;
            json = flags.remove("--json");
            let mut views = [
                ("--refs", Query::Refs),
                ("--callers", Query::Callers),
                ("--impact", Query::Impact),
                ("--memory", Query::Memory),
            ]
            .into_iter()
            .filter_map(|(flag, kind)| flags.remove(flag).then_some(kind));
            let kind = views.next().unwrap_or(Query::Inspect);
            if views.next().is_some() {
                return Err("choose only one inspect view".into());
            }
            let symbol = text(input.take().ok_or("missing symbol")?.into_os_string())?;
            input = values.remove("--project").map(PathBuf::from);
            Action::Query { kind, symbol }
        }
        "diff" | "review" => {
            json = flags.remove("--json");
            let baseline = input.take().ok_or("missing baseline directory")?;
            input = values.remove("--project").map(PathBuf::from);
            if command == "review" {
                Action::Review {
                    baseline,
                    protected,
                }
            } else {
                Action::Diff {
                    baseline,
                    effects_only: flags.remove("--effects"),
                }
            }
        }
        "fix" | "fmt" => {
            use panda_lang::project::EditMode;
            json = flags.remove("--json");
            let mode = if command == "fmt" {
                EditMode::Format
            } else {
                EditMode::Safe
            };
            Action::Edit {
                mode,
                preview: flags.remove("--dry-run"),
            }
        }
        "build" => {
            let native = match values.remove("--target").as_deref() {
                None => false,
                Some(t) if t == "wasm" => false,
                Some(t) if t == "native" => true,
                _ => return Err("expected --target wasm or --target native".into()),
            };
            let gui = match values.remove("--host").as_deref() {
                None => false,
                Some(h) if h == "gui" && native => true,
                Some(h) if h == "gui" => return Err("--host gui requires --target native".into()),
                Some(_) => return Err("build accepts only --host gui".into()),
            };
            let output = values.remove("-o").map(PathBuf::from);
            let target = if !native {
                for key in ["--emit", "--optimize"] {
                    if values.contains_key(key) {
                        return Err(format!("{key} requires --target native"));
                    }
                }
                BuildTarget::Wasm
            } else if let Some(emit) = values.remove("--emit") {
                if emit != "llvm-ir" {
                    return Err("expected --emit llvm-ir".into());
                }
                if output.is_none() {
                    return Err("--emit llvm-ir requires -o <output>".into());
                }
                if values.contains_key("--optimize") {
                    return Err(
                        "--optimize applies to executables and cannot be used with --emit llvm-ir"
                            .into(),
                    );
                }
                BuildTarget::Native {
                    gui,
                    emit: NativeOutput::LlvmIr,
                }
            } else {
                let optimization = match values.remove("--optimize").as_deref() {
                    None => Optimization::default(),
                    Some(s) if s == "size" => Optimization::Size,
                    Some(s) if s == "balanced" => Optimization::Balanced,
                    Some(s) if s == "speed" => Optimization::Speed,
                    _ => return Err("expected --optimize size, balanced or speed".into()),
                };
                BuildTarget::Native {
                    gui,
                    emit: NativeOutput::Executable(optimization),
                }
            };
            Action::Build { target, output }
        }
        "serve" => {
            let listen = text(values.remove("--listen").ok_or("missing --listen")?)?
                .parse::<std::net::SocketAddr>()
                .ok()
                .filter(|a| a.ip().is_loopback())
                .ok_or("expected --listen with an explicit loopback IP and port")?;
            let max_requests = values
                .remove("--max-requests")
                .map(|v| {
                    text(v)?
                        .parse::<usize>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or_else(|| "expected positive --max-requests".to_owned())
                })
                .transpose()?;
            Action::Serve {
                listen,
                max_requests,
                workers: worker_count(values.remove("--workers"))?,
            }
        }
        "batch" => Action::Batch {
            workers: worker_count(values.remove("--workers"))?,
        },
        "run" => {
            let profile = match values.remove("--profile").as_deref() {
                None => false,
                Some(p) if p == "memory" => true,
                _ => return Err("expected --profile memory".into()),
            };
            let grants = panda_lang::Grants {
                arguments,
                allow_env: values.remove("--allow-env").map(text).transpose()?,
                allow_list: values.remove("--allow-list").map(text).transpose()?,
                allow_clock: flags.remove("--allow-clock"),
                allow_read,
                allow_create: values.remove("--allow-create").map(text).transpose()?,
                allow_native: values.remove("--allow-native").map(text).transpose()?,
                http: None,
                allow_http: values.remove("--allow-http").map(text).transpose()?,
                mock_network: values.remove("--mock-network").map(text).transpose()?,
            };
            if !grants.valid_network() {
                return Err(
                    "expected one HTTP(S) URL without credentials or a mock response".into(),
                );
            }
            if !grants.valid_arguments() {
                return Err("program arguments exceed the host limit".into());
            }
            Action::Run {
                grants,
                profile,
                last_use: !profile || !flags.remove("--no-last-use"),
            }
        }
        _ => return Err(format!("unknown command '{command}'")),
    };
    if matches!(
        action,
        Action::Fetch
            | Action::Check
            | Action::Test(_)
            | Action::Lint
            | Action::Serve { .. }
            | Action::Batch { .. }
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
        Action::Lsp
        | Action::Capabilities(_)
        | Action::Init { .. }
        | Action::Verify(_)
        | Action::Review { .. }
        | Action::VerifyDocs { .. } => input.unwrap_or_else(|| PathBuf::from(".")),
        Action::Bind { .. } => input.ok_or("missing binding plan")?,
        Action::Add { .. }
        | Action::AddSdk { .. }
        | Action::AddGit { .. }
        | Action::Update { .. }
        | Action::Remove => input.ok_or("missing package name")?,
        _ => match input {
            Some(path) => path,
            None if panda_lang::project::has_manifest(Path::new(".")) => PathBuf::from("."),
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
