#![forbid(unsafe_code)]

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

mod cli;
mod serve;
use cli::{Action, HELP, Request, parse_args};
use panda_lang::{
    Diagnostic,
    project::{self, Lock, Problem, Project, Result},
};
use serde_json::json;

fn native_sysroot() -> io::Result<PathBuf> {
    let result = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .map_err(|err| io::Error::other(format!("cannot start rustc for native build: {err}")))?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "cannot locate rustc sysroot: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    let path = std::str::from_utf8(&result.stdout)
        .map_err(|_| io::Error::other("rustc sysroot must be UTF-8"))?;
    let path = PathBuf::from(path.trim_end_matches(['\r', '\n']));
    if !path.is_absolute() {
        return Err(io::Error::other("expected an absolute rustc sysroot"));
    }
    Ok(path)
}

fn remap(command: &mut Command, path: &Path, to: &str) {
    if let Some(from) = path.to_str().filter(|_| path.parent().is_some()) {
        command
            .arg("--remap-path-prefix")
            .arg(format!("{from}={to}"));
    }
}

// Inlined standard library code can carry the local rust-src path even
// when the translated program reaches rustc over stdin. The linker can
// independently add paths to its debug records.
fn native_rustc(sysroot: &Path) -> Command {
    let mut command = Command::new("rustc");
    command.args([
        "--edition=2021",
        "-Copt-level=2",
        "-Cpanic=abort",
        "-Cstrip=symbols",
    ]);
    if let Ok(cwd) = std::env::current_dir() {
        remap(&mut command, &cwd, "/panda/build");
    }
    remap(&mut command, sysroot, "/rustc");
    command
}

// The native tool sees only a staged file. All destinations are installed
// through the same output policy as Wasm modules and generated documentation.
fn compile_native(binary: &Path, unit: &str, zlib: bool) -> io::Result<()> {
    let sysroot = native_sysroot()?;
    let mut rustc = native_rustc(&sysroot);
    let _bridge = if zlib {
        Some(build_zlib(&mut rustc, &sysroot)?)
    } else {
        None
    };
    let mut child = rustc
        .args(["--crate-name", "panda_program", "-o"])
        .arg(binary)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| io::Error::other(format!("cannot start rustc for native build: {err}")))?;
    let sent = child.stdin.take().unwrap().write_all(unit.as_bytes());
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(io::Error::other(format!(
            "native build failed: {}",
            stderr.trim()
        )));
    }
    sent
}

// Never compile source, scripts or linker flags from a dependency. The SDK
// sources are embedded in the compiler, with one small private FFI crate.
fn build_zlib(rustc: &mut Command, sysroot: &Path) -> io::Result<tempfile::TempDir> {
    use std::ffi::OsString;
    let temp = tempfile::tempdir()?;
    let file = |s: &str| temp.path().join(s);
    let compile = |tool: &str, command: &mut Command| -> io::Result<()> {
        let result = command
            .output()
            .map_err(|e| io::Error::other(format!("native zlib needs {tool}: {e}")))?;
        if !result.status.success() {
            return Err(io::Error::other(format!(
                "native zlib SDK build failed ({tool}): {}",
                String::from_utf8_lossy(&result.stderr).trim()
            )));
        }
        Ok(())
    };
    std::fs::write(file("bridge.c"), include_bytes!("../sdk/bridge/zlib.c"))?;
    std::fs::write(file("bridge.rs"), include_bytes!("../sdk/bridge/zlib.rs"))?;
    compile(
        "cc",
        Command::new("cc").current_dir(temp.path()).args([
            "-std=c11", "-O2", "-g0", "-fPIC", "-c", "bridge.c", "-o", "bridge.o",
        ]),
    )?;
    let mut bridge = native_rustc(sysroot);
    remap(&mut bridge, temp.path(), "/panda/bridge");
    compile(
        "rustc",
        bridge
            .args(["--crate-name", "panda_zlib", "--crate-type", "rlib"])
            .arg(file("bridge.rs"))
            .arg("-o")
            .arg(file("libpanda_zlib.rlib")),
    )?;
    let mut dep = OsString::from("panda_zlib=");
    dep.push(file("libpanda_zlib.rlib"));
    let mut object = OsString::from("link-arg=");
    object.push(file("bridge.o"));
    rustc
        .arg("--extern")
        .arg(dep)
        .arg("-C")
        .arg(object)
        .args(["-C", "link-arg=-lz"]);
    Ok(temp)
}

// Both single files and projects use the same targets, host and exit codes.
enum Input {
    File(PathBuf, String),
    Project(Project),
}

impl Input {
    fn read(input: &Path, policy: Lock) -> Result<Self> {
        if input.is_dir() {
            return Ok(Self::Project(Project::open(input, policy)?));
        }
        let text = project::read_source(input)?;
        Ok(Self::File(input.to_owned(), text))
    }

    fn problem(path: &Path, source: &str, error: Diagnostic) -> Problem {
        let path = path.to_string_lossy();
        Problem {
            rendered: error.render(&path, source),
            diagnostic: error.json(&path),
        }
    }

    fn check(&self) -> Result<panda_lang::ir::Module> {
        match self {
            Self::File(path, text) => {
                panda_lang::check(text).map_err(|e| Self::problem(path, text, e))
            }
            Self::Project(project) => project.check(true),
        }
    }

    fn compile(&self) -> Result<Vec<u8>> {
        match self {
            Self::File(path, text) => {
                panda_lang::compile(text).map_err(|e| Self::problem(path, text, e))
            }
            Self::Project(project) => project.compile(false, true),
        }
    }

    fn trace(&self, last_use: bool) -> Result<panda_lang::MemoryTrace> {
        match self {
            Self::File(path, text) => panda_lang::trace(text, &path.to_string_lossy(), last_use)
                .map_err(|e| Self::problem(path, text, e)),
            Self::Project(project) => project.trace(last_use),
        }
    }

    fn plan_build(
        input: &Path,
        requested: Option<PathBuf>,
        native: bool,
        policy: Lock,
    ) -> Result<(Self, project::Output)> {
        if input.is_dir() {
            let project = Project::open(input, Lock::Read)?;
            let output = project::Artifact::Package(&project).plan(requested, native, policy)?;
            Ok((Self::Project(project), output))
        } else {
            let (text, output) = project::Output::plan_standalone(input, requested, native)?;
            Ok((Self::File(input.to_owned(), text), output))
        }
    }
}

fn print_line(line: impl std::fmt::Display) -> Result<()> {
    writeln!(io::stdout().lock(), "{line}").map_err(|e| Problem::input(Path::new("stdout"), e))
}

// This explicit developer command launches code in the named trusted checkout.
// Normal project discovery and verification never execute website scripts.
fn verify_docs(input: &Path, sync: bool) -> Result<bool> {
    let marker = std::fs::read(input.join("package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let script = "scripts/verify-docs.js";
    if !marker.is_some_and(|pkg| pkg["name"] == "panda-lang-website")
        || !input.join(script).is_file()
    {
        return Err(Problem::input(
            input,
            "expected a trusted panda-lang-website checkout",
        ));
    }
    let executable = std::env::current_exe().map_err(|e| Problem::input(input, e))?;
    let mut command = Command::new("node");
    command
        .current_dir(input)
        .env("PANDA", executable)
        .arg(script);
    if sync {
        command.arg("--sync");
    }
    let status = command
        .status()
        .map_err(|e| Problem::input(input, format!("could not start Node.js: {e}")))?;
    Ok(status.success())
}

fn perform(request: Request) -> Result<bool> {
    let Request {
        action,
        input,
        locked,
        json,
    } = request;
    let policy = if locked {
        Lock::Locked
    } else if matches!(
        action,
        Action::Check
            | Action::Lint
            | Action::Doc { .. }
            | Action::Query { .. }
            | Action::Diff { .. }
    ) {
        Lock::Read
    } else {
        Lock::Update
    };
    let package = || {
        input
            .to_str()
            .ok_or_else(|| Problem::input(&input, "expected a package name"))
    };
    match action {
        Action::VerifyDocs { sync } => return verify_docs(&input, sync),
        Action::Init { library, name } => {
            project::init_with_name(&input, library, name.as_deref())?
        }
        Action::Generate { filename } => {
            let result = project::generate(&input, &filename)?;
            if json {
                print_line(result.json)?;
            } else {
                print_line(result.text)?;
            }
        }
        Action::Bind { output } => project::bind(&input, &output)?,
        Action::Pack { source, output } => {
            let project = Project::open(&input, Lock::Locked)?;
            if source {
                project.pack_source(&output)?;
            } else {
                project.pack(&output)?;
            }
        }
        Action::Lock => {
            Project::open(&input, Lock::Update)?;
        }
        Action::AddGit { git, rev, version } => {
            project::add_git(Path::new("."), package()?, &git, &rev, &version)?
        }
        Action::Update { rev } => project::update_git(Path::new("."), package()?, &rev)?,
        Action::Fetch => project::fetch_dependencies(&input, locked)?,
        Action::Add { path, version } => {
            project::edit_dependency(Path::new("."), package()?, Some((&path, &version)))?
        }
        Action::AddSdk { version } => project::add_sdk(Path::new("."), package()?, &version)?,
        Action::Remove => project::edit_dependency(Path::new("."), package()?, None)?,
        Action::Lsp => {
            return project::language_server(io::stdin().lock(), io::stdout().lock())
                .map_err(|e| Problem::input(Path::new("stdio"), e));
        }
        Action::Capabilities(query) => {
            let answer = match query {
                cli::CapabilityQuery::Catalog(filter) => project::capabilities(filter.as_deref()),
                cli::CapabilityQuery::Find(name) => project::find_capabilities(&name),
            };
            if json {
                print_line(answer.json)?;
            } else {
                print_line(answer.text)?;
            }
        }
        Action::Check => {
            let errors = project::diagnostics(&input, policy)?;
            if json {
                let diagnostics: Vec<_> = errors.iter().map(|p| &p.diagnostic).collect();
                print_line(json!({"version":1,"ok":errors.is_empty(),"diagnostics":diagnostics}))?;
            } else {
                for error in &errors {
                    eprintln!("{}", error.rendered.trim_end());
                }
            }
            return Ok(errors.is_empty());
        }
        Action::Build { native, output } => {
            // Plan without side effects. Refresh a stale lock only when the
            // complete staged output can be published.
            let (program, destination) = Input::plan_build(&input, output, native, policy)?;
            if native {
                let (unit, zlib) = match &program {
                    Input::Project(p) => p.native_build()?,
                    Input::File(path, text) => (
                        panda_lang::native::emit(&program.check()?)
                            .map_err(|err| Input::problem(path, text, err))?,
                        false,
                    ),
                };
                destination.write_with(|binary| compile_native(binary, &unit, zlib))?;
            } else {
                let bytes = program.compile()?;
                destination.write(&bytes)?;
            }
        }
        Action::Serve {
            listen,
            workers,
            max_requests,
        } => {
            let checked = Input::read(&input, policy)?.check()?;
            let service =
                panda_lang::HttpService::new(&checked).map_err(|e| Problem::input(&input, e))?;
            serve::listen(service, listen, workers, max_requests)
                .map_err(|e| Problem::input(&input, e))?;
        }
        Action::Batch { workers } => {
            let checked = Input::read(&input, policy)?.check()?;
            let jobs = panda_lang::Batch::new(&checked).map_err(|e| Problem::input(&input, e))?;
            let output = jobs
                .execute(io::stdin().lock(), workers)
                .map_err(|e| Problem::input(&input, e))?;
            io::stdout()
                .lock()
                .write_all(&output)
                .map_err(|e| Problem::input(Path::new("stdout"), e))?;
        }
        Action::Run {
            profile,
            last_use,
            grants,
        } => {
            let program = Input::read(&input, policy)?;
            let fail = |e: wasmi::Error| {
                if let Some(error) = e.downcast_ref::<panda_lang::EntryFailure>() {
                    Problem::input(&input, error)
                } else {
                    Problem::input(&input, format!("Wasm execution failed: {e}"))
                }
            };
            if profile {
                let report = program
                    .trace(last_use)?
                    .execute_with_grants(io::stdin().lock(), io::stdout().lock(), grants)
                    .map_err(fail)?;
                writeln!(io::stderr().lock(), "{report}").map_err(|e| Problem::input(&input, e))?;
            } else {
                panda_lang::execute_with_grants(
                    &program.compile()?,
                    io::stdin().lock(),
                    io::stdout().lock(),
                    grants,
                )
                .map_err(fail)?;
            }
        }
        Action::Lint | Action::Verify(_) | Action::Review { .. } => {
            let (ok, report) = match action {
                Action::Review {
                    baseline,
                    protected,
                } => project::review(&input, &baseline, &protected)?,
                Action::Verify(host) => project::verify_for(&input, host),
                _ => project::lint(&input, policy)?,
            };
            if json {
                print_line(report.json)?;
            } else if ok && !report.text.is_empty() {
                print_line(report.text)?;
            } else if !ok {
                writeln!(io::stderr().lock(), "{}", report.text)
                    .map_err(|e| Problem::input(&input, e))?;
            }
            return Ok(ok);
        }
        Action::Doc { output } => {
            let project = Project::open(&input, policy)?;
            let dest = output.map(|path| project.output(&path)).transpose()?;
            let answer = project.documentation()?;
            let body = if json {
                answer.json.to_string()
            } else {
                answer.text
            };
            if let Some(dest) = dest {
                dest.write(format!("{body}\n").as_bytes())?;
            } else {
                print_line(body)?;
            }
        }
        Action::Query { kind, symbol } => {
            let answer = Project::open(&input, policy)?.query(kind, &symbol)?;
            if json {
                print_line(answer.json)?;
            } else {
                print_line(answer.text)?;
            }
        }
        Action::Diff {
            baseline,
            effects_only,
        } => {
            let old = Project::open(&baseline, policy)?;
            let answer = Project::open(&input, policy)?.diff(&old, effects_only)?;
            if json {
                print_line(answer.json)?;
            } else {
                print_line(answer.text)?;
            }
        }
        Action::Edit { mode, preview } => {
            if json {
                print_line(project::edit_json(&input, mode, preview)?)?;
            } else {
                for edit in project::edit(&input, mode, preview)? {
                    print_line(edit.file.display())?;
                }
            }
        }
        Action::Test(mode) => {
            let tests = Project::open(&input, policy)?.test_with(mode)?;
            let passed = tests.iter().filter(|t| t.passed).count();
            let ok = passed == tests.len();
            if json {
                print_line(json!({"version":1,"ok":ok,"tests":tests,"diagnostics":[]}))?;
            } else {
                for t in &tests {
                    let status = if t.passed { "ok" } else { "FAILED" };
                    print_line(format_args!("{status} {}", t.name))?;
                    if let Some(error) = &t.error {
                        print_line(format_args!("  {error}"))?;
                        if let Some(token) = t.replay() {
                            print_line(format_args!("  panda test --replay {token}"))?;
                        }
                    }
                }
                print_line(format_args!(
                    "{passed} passed, {} failed",
                    tests.len() - passed
                ))?;
            }
            return Ok(ok);
        }
    }
    Ok(true)
}

fn main() -> ExitCode {
    match parse_args() {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(request)) => {
            let json = request.json;
            let view = match request.action {
                Action::Query { kind, .. } => Some(kind),
                _ => None,
            };
            match perform(request) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => {
                    if json {
                        let mut report = project::report(Some(&e));
                        if let Some(view) = view {
                            report["view"] = json!(view);
                        }
                        let _ = print_line(report);
                    } else {
                        eprintln!("{}", e.rendered.trim_end());
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Err(message) => {
            eprintln!("panda: {message}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}
