//! Record only the input files and oracle of the real console fixtures.
//! The audit can replay them against instrumented SDK bodies after the
//! three regular hosts have independently passed the same assertions.
use super::Program;
use std::{ffi::OsStr, fs, path::Path};

fn copy_sources(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let kind = entry.file_type().unwrap();
        let dest = to.join(&name);
        if kind.is_dir() && name != "target" {
            fs::create_dir(&dest).unwrap();
            copy_sources(&entry.path(), &dest);
        } else if kind.is_file()
            && (name == "Panda.toml"
                || name == "Panda.lock"
                || dest.extension().is_some_and(|ext| ext == "panda"))
        {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

pub(super) fn capture(
    root: &OsStr,
    program: &Program,
    input: &[u8],
    expected: &str,
    error: Option<&str>,
) {
    let work = program.work.path();
    let dir = tempfile::tempdir_in(root).unwrap().keep();
    copy_sources(work, &dir);
    fs::write(dir.join("stdin"), input).unwrap();
    fs::write(dir.join("stdout"), expected).unwrap();
    let case = serde_json::json!({
        "source": program.source.strip_prefix(work).unwrap(),
        "test": std::thread::current().name(),
        "error": error,
    });
    fs::write(dir.join("case.json"), case.to_string()).unwrap();
}
