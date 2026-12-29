#![forbid(unsafe_code)]

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{self, Command, ExitCode, Stdio},
};

mod cli;
use cli::{Action, HELP, Request, parse_args};
use panda_lang::{
    Diagnostic,
    project::{self, Lock, Problem, Project, Result},
};
use serde_json::json;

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

    fn output(&self, requested: Option<PathBuf>, native: bool) -> Result<PathBuf> {
        let ext = if native {
            env::consts::EXE_EXTENSION
        } else {
            "wasm"
        };
        match self {
            Self::File(path, _) => {
                let output = requested.unwrap_or_else(|| path.with_extension(ext));
                project::validate_output_path(&output)?;
                Ok(output)
            }
            Self::Project(project) => {
                let output = if let Some(output) = requested {
                    output
                } else {
                    let dir = project.directory().join("target");
                    if !dir.try_exists().map_err(|e| Problem::input(&dir, e))? {
                        fs::create_dir(&dir).map_err(|e| Problem::input(&dir, e))?;
                    }
                    if !dir
                        .symlink_metadata()
                        .map_err(|e| Problem::input(&dir, e))?
                        .is_dir()
                    {
                        return Err(Problem::input(&dir, "expected a build directory"));
                    }
                    let mut filename = project.app_name().to_owned();
                    if !ext.is_empty() {
                        filename.push('.');
                        filename.push_str(ext);
                    }
                    dir.join(filename)
                };
                project.validate_output(&output)?;
                Ok(output)
            }
        }
    }
}

fn print_line(line: impl std::fmt::Display) -> Result<()> {
    writeln!(io::stdout().lock(), "{line}").map_err(|e| Problem::input(Path::new("stdout"), e))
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
        Action::Init { library } => project::init(&input, library)?,
        Action::Lock => {
            Project::open(&input, Lock::Update)?;
        }
        Action::Add { path, version } => {
            project::edit_dependency(Path::new("."), package()?, Some((&path, &version)))?
        }
        Action::Remove => project::edit_dependency(Path::new("."), package()?, None)?,
        Action::Check => {
            let program = Input::read(&input, policy)?;
            if json && let Input::Project(p) = &program {
                p.diagnose()?;
            } else {
                program.check()?;
            }
            if json {
                print_line(project::report(None))?;
            }
        }
        Action::Build { native, output } => {
            let program = Input::read(&input, policy)?;
            if native {
                let unit = panda_lang::native::emit(&program.check()?);
                let dest = program.output(output, true)?;
                write_native(&input, &dest, &unit).map_err(|e| Problem::input(&dest, e))?;
            } else {
                let bytes = program.compile()?;
                let dest = program.output(output, false)?;
                write_module(&input, &dest, &bytes).map_err(|e| Problem::input(&dest, e))?;
            }
        }
        Action::Run { profile, last_use } => {
            let program = Input::read(&input, policy)?;
            let fail = |e| Problem::input(&input, format!("Wasm execution failed: {e}"));
            if profile {
                let report = program
                    .trace(last_use)?
                    .execute(io::stdout().lock())
                    .map_err(fail)?;
                writeln!(io::stderr().lock(), "{report}").map_err(|e| Problem::input(&input, e))?;
            } else {
                panda_lang::execute(&program.compile()?, io::stdout().lock()).map_err(fail)?;
            }
        }
        Action::Lint | Action::Verify => {
            let (ok, report) = if matches!(action, Action::Verify) {
                project::verify(&input)
            } else {
                project::lint(&input, policy)?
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
            let answer = project.documentation()?;
            let body = if json {
                answer.json.to_string()
            } else {
                answer.text
            };
            if let Some(dest) = output {
                project.validate_output(&dest)?;
                write_module(&input, &dest, format!("{body}\n").as_bytes())
                    .map_err(|e| Problem::input(&dest, e))?;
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
        Action::Test => {
            let tests = Project::open(&input, policy)?.test()?;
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
