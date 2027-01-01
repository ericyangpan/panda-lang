//! Install compiler-bundled source as an ordinary relative path dependency.
use super::{Batch, Change, Guards, Problem, Project, Result, names, tree};
use crate::project::{install::CreatedDirectories, layout, paths};
use std::path::Path;

pub(super) fn bundled(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    macro_rules! bundled {
        ($name:literal) => {
            (
                include_str!(concat!("../../../sdk/", $name, "/Panda.toml")),
                include_str!(concat!("../../../sdk/", $name, "/Panda.lock")),
                include_str!(concat!("../../../sdk/", $name, "/src/", $name, ".panda")),
            )
        };
    }
    Some(match name {
        "base64" => bundled!("base64"),
        "csv" => bundled!("csv"),
        "hex" => bundled!("hex"),
        "url" => bundled!("url"),
        _ => return None,
    })
}

fn package(root: &Path, name: &str) -> Result<tree::Tree> {
    let (manifest, lock, source) = bundled(name).ok_or_else(|| {
        Problem::input(
            &root.join(names::MANIFEST),
            format!("unknown SDK package '{name}', expected base64, csv, hex or url"),
        )
    })?;
    Ok(tree::Tree::from([
        (names::MANIFEST.into(), manifest.into()),
        (names::LOCKFILE.into(), lock.into()),
        (format!("src/{name}.panda").into(), source.into()),
        ("LICENSE".into(), include_str!("../../../LICENSE").into()),
        (".gitattributes".into(), "* -text\n".into()),
    ]))
}

pub(super) fn install(
    root: &Path,
    name: &str,
    commit: impl FnOnce(&Guards) -> Result<()>,
) -> Result<()> {
    let files = package(root, name)?;
    let current = Project::resolve(root, None)?;
    let inputs = current.project_inputs()?;
    let store = root.join("vendor");
    let dir = store.join(name);
    let src = dir.join("src");
    let mut dirs = CreatedDirectories::default();
    if !layout::real_directory(&store)? {
        dirs.create(&store).map_err(|e| Problem::input(&store, e))?;
    }
    let existing = paths::entry(&dir)?;
    if let Some(kind) = existing {
        layout::plain_directory(&dir, kind)?;
        layout::plain_directory(&src, paths::required(&src)?)?;
    } else {
        for path in [&dir, &src] {
            dirs.create(path).map_err(|e| Problem::input(path, e))?;
        }
    }

    // The four bundled packages are leaves. Lock the original graph and all
    // new directories together, including the parent of the package.
    let guards = Guards::acquire([root, &store, &dir, &src], inputs.directories())?;
    let destinations: Vec<_> = files.keys().map(|file| dir.join(file)).collect();
    let changes: Vec<_> = destinations
        .iter()
        .zip(files.values())
        .filter(|_| existing.is_none())
        .map(|(path, text)| Change {
            path,
            original: None,
            text,
        })
        .collect();
    let batch = Batch {
        changes: &changes,
        inputs: None,
    };
    let installed = batch.install_under(&guards, || {
        dirs.verify()?;
        inputs.verify(None)?;
        for path in [&store, &dir, &src] {
            layout::plain_directory(path, paths::required(path)?)?;
        }
        Ok(())
    })?;
    tree::verify_batch(&dir, &files, &installed).map_err(|_| {
        Problem::input(
            &dir,
            "directory differs from the bundled SDK package, move it aside or use --path",
        )
    })?;
    // Keep rollback active until the regular path resolver and both project
    // file publications have succeeded.
    let library = Project::resolve_within(&dir, None, Some(&dir))?;
    library.checked_index(None)?;
    commit(&guards)?;
    installed.keep();
    dirs.keep();
    Ok(())
}
