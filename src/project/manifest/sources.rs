//! A source package is an ordinary project whose entire graph travels with it.
use super::{Lock, Package, Problem, Project, Result, Revision, names, tree};
use crate::project::pack::{INTERFACE, OBJECT};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, InlineTable, Table, value};

fn manifest(name: &str, package: &Package, root: bool) -> String {
    let mut doc = DocumentMut::new();
    doc["package"] = Table::new().into();
    doc["package"]["name"] = value(name);
    doc["package"]["version"] = value(package.version.to_string());
    if let Some(app) = &package.app_name {
        doc["app"] = Table::new().into();
        doc["app"]["name"] = value(app);
    }
    if !package.dependencies.is_empty() {
        doc["dependencies"] = Table::new().into();
        let prefix = if root { "deps" } else { ".." };
        for (dep, requirement) in &package.dependencies {
            let mut spec = InlineTable::new();
            spec.insert("path", format!("{prefix}/{dep}").into());
            spec.insert("version", requirement.version.clone().into());
            doc["dependencies"][dep] = value(spec);
        }
    }
    doc.to_string()
}

impl Project {
    /// Copy only resolved compilation inputs. Binary dependencies retain their
    /// checked interface and companion object, never an invented source body.
    pub fn pack_source(&self, destination: &Path) -> Result<()> {
        let plan = self.publication(Lock::Locked)?;
        self.checked_index(None)?;
        let mut files = tree::Tree::new();
        // Dependency digests cover the original bytes, including CRLF.
        files.insert(".gitattributes".into(), "*.panda -text\nPanda.pandai -text\nPanda.pandao -text\nPanda.toml text eol=lf\nPanda.lock text eol=lf\n".into());
        for (name, package) in &self.packages {
            let root = name == &self.name;
            let prefix = if root {
                PathBuf::new()
            } else {
                Path::new("deps").join(name)
            };
            let sources = self.sources.iter().filter(|file| &file.package == name);
            if sources.clone().any(|file| file.bundle.is_some()) {
                for member in [INTERFACE, OBJECT] {
                    files.insert(
                        prefix.join(member),
                        Revision::required(&package.dir.join(member))?.text,
                    );
                }
                continue;
            }
            files.insert(prefix.join(names::MANIFEST), manifest(name, package, root));
            for file in sources {
                let mut path = prefix.join("src");
                if !file.module.is_empty() {
                    path.extend(file.module.split('.'));
                }
                path.push(file.path.file_name().unwrap());
                files.insert(path, file.text.clone());
            }
        }
        let lock = self.encode_resolution(false)?;
        files.insert(names::LOCKFILE.into(), lock.clone());
        tree::install(
            destination,
            &files,
            Some(self.project_inputs()?),
            || plan.verify_current(),
            |staged| {
                let copy = Self::resolve(staged, None)?;
                if copy.lock_text()? != lock {
                    return Err(Problem::input(
                        destination,
                        "packaged dependency graph changed",
                    ));
                }
                copy.checked_index(None)?;
                Ok(())
            },
        )
    }
}
