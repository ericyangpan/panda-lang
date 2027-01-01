//! Adopt an existing source tree or scaffold a new package.
use super::{Inputs, Resolved, check_app_name, encode_lock, load_sources};
use crate::project::{
    Problem, Result, artifact,
    files::{self, Batch, Change},
    install::{CreatedDirectories, identity},
    layout,
    names::{self, initial_package},
    paths,
};
use std::{borrow::Cow, path::Path};
use toml_edit::value;

const MATH: &str = "pub fn square(_ n: Int) -> Int
  fails Overflow

  try (n * n)
";

const MATH_TEST: &str = "fn test_square()
  match square(12)
    Ok(value) -> assert(value == 144)
    Err(_) -> assert(false)

fn test_overflow()
  match square(Int.max)
    Ok(_) -> assert(false)
    Err(_) -> assert(true)
";

const MAIN: &str = "use math.square

fn main()
  uses Console

  match square(12)
    Ok(value) -> do print(value)
    Err(_) -> do print(-1)
";

fn directory_name(dir: &Path) -> Result<&str> {
    dir.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Problem::input(dir, "expected a UTF-8 directory name"))
}

// Preserve a verified, explicitly supplied spelling. With '.' or '..' the
// host may only expose NFD, so use NFC if it round-trips to this exact entry.
fn existing_name<'a>(root: &'a Path, dir: &'a Path) -> Result<Cow<'a, str>> {
    let stored = directory_name(dir)?;
    if paths::decomposes(dir) {
        if let Some(input) = root.file_name().and_then(|name| name.to_str())
            && !root.is_symlink()
            && names::decomposed_spelling(input, stored)
        {
            return Ok(Cow::Borrowed(input));
        }
        let composed = crate::nfc(stored);
        if names::decomposed_spelling(&composed, stored) {
            return Ok(composed);
        }
    }
    Ok(Cow::Borrowed(stored))
}

pub fn create(root: &Path, library: bool) -> Result<()> {
    create_named(root, library, None)
}

fn create_named(root: &Path, library: bool, name: Option<&str>) -> Result<()> {
    let app = directory_name(root)?;
    if !library {
        check_app_name(root, app)?;
    }
    let package = initial_package(root, app, name)?;
    paths::check_parents(root)?;
    paths::entry(root)?;
    layout::check_destination(root)?;
    let mut created = CreatedDirectories::default();
    let directory = created.create(root).map_err(|e| Problem::input(root, e))?;
    scaffold(root, &package, app, library, directory)?;
    created.keep();
    Ok(())
}

/// Create a directory or adopt an existing source tree.
pub fn init(root: &Path, library: bool) -> Result<()> {
    init_with_name(root, library, None)
}

/// An explicit package name never changes the directory or application name.
pub fn init_with_name(root: &Path, library: bool, name: Option<&str>) -> Result<()> {
    if !root.try_exists().map_err(|e| Problem::input(root, e))? {
        return create_named(root, library, name);
    }
    paths::check_directory(root)?;
    let dir = root.canonicalize().map_err(|e| Problem::input(root, e))?;
    if !dir.is_dir() {
        return Err(Problem::input(root, "expected an existing directory"));
    }
    let app = existing_name(root, &dir)?;
    let package = initial_package(root, &app, name)?;
    scaffold(root, &package, &app, library, &identity(&dir)?)
}

// Initialization has no manifest to resolve yet. Bind the template choice
// to the same directory and source revisions used for package resolution.
#[derive(PartialEq, Eq)]
struct InitialTree {
    inputs: Inputs,
    src: Option<same_file::Handle>,
    has_entry: bool,
}

impl InitialTree {
    fn read(root: &Path, name: &str) -> Result<Self> {
        let mut inputs = Inputs::new(root)?;
        layout::package_directory(root)?;
        for file in names::PROJECT_FILES {
            let path = root.join(file);
            if paths::entry(&path)?.is_some() {
                return Err(Problem::input(&path, "already exists"));
            }
        }
        let src = root.join("src");
        let mut has_entry = false;
        let src = if src.try_exists().map_err(|e| Problem::input(&src, e))? {
            let directory = identity(&src)?;
            let sources = load_sources(root, name, &mut inputs)?;
            has_entry = sources.iter().any(|source| {
                source.module.is_empty()
                    && crate::parser::parse_at(&source.text, 0, true)
                        .is_ok_and(|unit| unit.module.entry.is_some())
            });
            Some(directory)
        } else {
            None
        };
        Ok(Self {
            inputs,
            src,
            has_entry,
        })
    }

    fn install(&self, name: &str, changes: &[Change<'_>]) -> Result<()> {
        let root = &self.inputs.root;
        Batch {
            changes,
            inputs: Some(&self.inputs),
        }
        .install(|| {
            if Self::read(root, name)? != *self {
                return Err(Problem::input(
                    root,
                    "project inputs changed during initialization",
                ));
            }
            Ok(())
        })
        .map(files::Installed::keep)
    }
}

fn scaffold(
    root: &Path,
    name: &str,
    app: &str,
    library: bool,
    expected: &same_file::Handle,
) -> Result<()> {
    let mut tree = InitialTree::read(root, name)?;
    if tree.inputs.directory != *expected {
        return Err(Problem::input(
            root,
            "project directory changed during initialization",
        ));
    }
    const VERSION: &str = "0.1.0";
    let lock = encode_lock(
        root,
        name,
        vec![Resolved {
            name,
            version: VERSION.into(),
            dependencies: vec![],
            sha256: None,
            source: None,
        }],
    )?;
    let mut files = vec![];
    let ignore = artifact::gitignore();
    for (file, text) in [
        (".gitignore", ignore.as_str()),
        (
            ".gitattributes",
            "*.panda text eol=lf\nPanda.lock text eol=lf\nPanda.toml text eol=lf\n",
        ),
    ] {
        let path = root.join(file);
        paths::entry(&path)?;
        if files::read(&path)?.is_none() {
            files.push((path, text));
        }
    }

    let src = root.join("src");
    let samples = tree.inputs.files.is_empty();
    let application = !library && (samples || tree.has_entry);
    if application {
        check_app_name(root, app)?;
    }
    let mut dirs = CreatedDirectories::default();
    if tree.src.is_none() {
        dirs.create(&src).map_err(|e| Problem::input(&src, e))?;
        tree.src = Some(identity(&src)?);
        tree.inputs.directories.insert(src.clone());
    }
    let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"{VERSION}\"\n\n");
    if application {
        manifest.push_str(&format!("[app]\nname = {}\n\n", value(app)));
    }
    manifest.push_str("[dependencies]\n");
    files.push((root.join(names::MANIFEST), manifest.as_str()));
    files.push((root.join(names::LOCKFILE), lock.as_str()));
    if samples {
        let math = src.join("math");
        if !layout::real_directory(&math)? {
            dirs.create(&math).map_err(|e| Problem::input(&math, e))?;
            tree.inputs.directories.insert(math.clone());
        }
        files.push((math.join("square.panda"), MATH));
        files.push((math.join("square_test.panda"), MATH_TEST));
        if !library {
            files.push((src.join("main.panda"), MAIN));
        }
    }
    let changes: Vec<_> = files
        .iter()
        .map(|(path, text)| Change {
            path,
            original: None,
            text,
        })
        .collect();
    tree.install(name, &changes)?;
    dirs.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn initialization_rechecks_the_adopted_tree_before_creating_files() {
        for action in [
            "add",
            "remove",
            "replace",
            "edit",
            "nested",
            "reserved",
            "swap_src",
            "swap_root",
            "notes",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("demo");
            let src = root.join("src");
            fs::create_dir_all(&src).unwrap();
            let source = src.join("custom.panda");
            if matches!(action, "remove" | "replace" | "edit") {
                fs::write(&source, MATH).unwrap();
            }
            let tree = InitialTree::read(&root, "demo").unwrap();
            let other = temp.path().join("other");
            match action {
                "add" => fs::write(&source, MATH).unwrap(),
                "remove" => fs::remove_file(&source).unwrap(),
                "replace" => {
                    fs::copy(&source, &other).unwrap();
                    fs::rename(&other, &source).unwrap();
                }
                "edit" => fs::write(&source, "changed").unwrap(),
                "nested" => fs::write(src.join(names::MANIFEST), "other").unwrap(),
                "reserved" => fs::write(root.join("target"), "other").unwrap(),
                "swap_src" => {
                    fs::rename(&src, &other).unwrap();
                    fs::create_dir(&src).unwrap();
                }
                "swap_root" => {
                    // Replace just the root. Moving an ancestor of an open
                    // directory can be denied on Windows, so move src first.
                    let saved = temp.path().join("saved_src");
                    fs::rename(&src, &saved).unwrap();
                    fs::rename(&root, &other).unwrap();
                    fs::create_dir(&root).unwrap();
                    fs::rename(saved, &src).unwrap();
                    assert_eq!(identity(&src).unwrap(), *tree.src.as_ref().unwrap());
                }
                "notes" => fs::write(src.join("notes.txt"), "ok").unwrap(),
                _ => unreachable!(),
            }
            let manifest = root.join(names::MANIFEST);
            let paths = [
                root.join(".gitignore"),
                manifest.clone(),
                root.join(names::LOCKFILE),
            ];
            let changes = paths.each_ref().map(|path| Change {
                path,
                original: None,
                text: "planned",
            });
            let result = tree.install("demo", &changes);
            if action == "notes" {
                result.unwrap();
                assert_eq!(fs::read(src.join("notes.txt")).unwrap(), b"ok");
                assert!(manifest.exists());
            } else {
                assert!(result.is_err(), "{action}");
                assert!(paths.iter().all(|path| !path.exists()), "{action}");
                assert!(!other.join(names::MANIFEST).exists());
            }
            for dir in [&root, &src] {
                assert!(fs::read_dir(dir).unwrap().all(|e| {
                    !e.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".panda-stage-")
                }));
            }
        }
    }
}
