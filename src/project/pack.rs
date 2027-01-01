//! Portable library packaging. Only the public view belongs in lookup and
//! documentation. The companion object supplies layouts and checked code.
mod bridge;
pub use bridge::bind;
mod encode;
mod link;
mod pil;
mod sdk;

use super::{
    Lock, Problem, Project, Result, Source,
    files::{Batch, Change, Installed},
    index::Index,
    install::{CreatedDirectories, identity},
    layout, manifest, output, paths,
};
use crate::{Span, ast::Visibility};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

pub(super) const INTERFACE: &str = "Panda.pandai";
pub(super) const OBJECT: &str = "Panda.pandao";
const FORMAT: u32 = 1;
const TARGET: &str = "panda-pil";
const ABI: &str = "pil-values-1";
const COMPILER: &str = env!("CARGO_PKG_VERSION");
const LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Public {
    contract: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    documentation: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    member_documentation: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    host_effects: BTreeSet<String>,
}
type Symbols = BTreeMap<String, Public>;

fn public(index: &Index<'_>) -> Symbols {
    let mut symbols = Symbols::new();
    for (name, sym) in &index.symbols {
        if sym.visibility != Visibility::Public
            || index.project.locate(sym.span).0.package != index.project.name
        {
            continue;
        }
        let d = index.documentation.get(name);
        symbols.insert(
            name.clone(),
            Public {
                contract: serde_json::json!(sym.contract.exported()),
                documentation: d.map(|d| d.text.clone()).unwrap_or_default(),
                member_documentation: d
                    .into_iter()
                    .flat_map(|d| &d.members)
                    .filter(|(_, (v, _))| *v == Visibility::Public)
                    .map(|(n, (_, s))| (n.clone(), s.clone()))
                    .collect(),
                host_effects: index.authority.report(name).unwrap_or_default().effects,
            },
        );
    }
    symbols
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Interface {
    format: u32,
    target: String,
    abi: String,
    compiler: String,
    package: String,
    version: String,
    implementation_sha256: String,
    symbols: Symbols,
}

impl Interface {
    fn contracts(&self) -> String {
        let api = self
            .symbols
            .iter()
            .map(|(key, s)| (key, &s.contract, &s.host_effects))
            .collect::<Vec<_>>();
        digest(
            serde_json::to_vec(&(
                self.format,
                &self.target,
                &self.abi,
                &self.compiler,
                &self.package,
                &self.version,
                api,
            ))
            .unwrap(),
        )
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Object {
    contract_sha256: String,
    modules: Vec<String>,
    code: pil::Code,
}

#[derive(Debug)]
enum Payload {
    Portable(Object),
    Bridge(bridge::Plan),
    Zlib,
}

#[derive(Debug)]
pub(super) struct Bundle {
    view: Interface,
    object: Payload,
    locations: BTreeMap<String, Span>,
}

impl Project {
    /// Produce one new directory. Do not expose an interface without its
    /// matching object or overwrite a previous package.
    pub fn pack(&self, destination: &Path) -> Result<()> {
        let root = &self.root;
        if self.packages.len() != 1 {
            return Err(Problem::input(
                root,
                "portable libraries must be self-contained",
            ));
        }
        let plan = self.publication(Lock::Locked)?;
        paths::check_parents(destination)?;
        paths::entry(destination)?;
        layout::check_destination(destination)?;
        output::check_filename(destination)?;
        let (index, checked) = self.checked_index(None)?;
        let mut view = Interface {
            format: FORMAT,
            target: TARGET.into(),
            abi: ABI.into(),
            compiler: COMPILER.into(),
            package: self.name.clone(),
            version: self.packages[&self.name].version.to_string(),
            implementation_sha256: String::new(),
            symbols: public(&index),
        };
        if view.symbols.is_empty() {
            return Err(Problem::input(root, "library has no public declarations"));
        }
        let mut seen = BTreeSet::new();
        let modules = self
            .sources
            .iter()
            .map(|s| &s.module)
            .filter(|m| seen.insert(*m))
            .cloned()
            .collect();
        let code = crate::stack::run(checked.module.deep, || pil::Code::compile(&index, &checked))
            .map_err(|e| self.problem(e))?;
        let object = Object {
            contract_sha256: view.contracts(),
            modules,
            code,
        };
        let body = serde_json::to_string(&object).map_err(|e| Problem::input(root, e))? + "\n";
        view.implementation_sha256 = digest(&body);
        let api = serde_json::to_string_pretty(&view).map_err(|e| Problem::input(root, e))? + "\n";
        // Exercise exactly the same compatibility and proof checks a loader
        // performs, including bounds on encoded and expanded instructions.
        read(destination, &api, &body)?;
        let mut dirs = CreatedDirectories::default();
        let created = dirs
            .create(destination)
            .map_err(|e| Problem::input(destination, e))?;
        let paths = [destination.join(OBJECT), destination.join(INTERFACE)];
        let changes = [
            Change {
                path: &paths[0],
                original: None,
                text: &body,
            },
            Change {
                path: &paths[1],
                original: None,
                text: &api,
            },
        ];
        plan.publish(
            Some(destination),
            || Ok(()),
            |guards| {
                Batch {
                    changes: &changes,
                    inputs: None,
                }
                .install_under(guards, || {
                    layout::check_destination(destination)?;
                    if identity(destination)? != *created {
                        return Err(Problem::input(destination, "library destination changed"));
                    }
                    Ok(())
                })
                .map(Installed::keep)
            },
        )?;
        dirs.keep();
        Ok(())
    }
}

pub(super) struct Loaded {
    pub name: String,
    pub package: manifest::Package,
    pub sources: Vec<Source>,
}

pub(super) fn read(dir: &Path, api: &str, body: &str) -> Result<Loaded> {
    let header = dir.join(INTERFACE);
    let binary = dir.join(OBJECT);
    let fail = |s: &str| Problem::input(&header, s);
    if api.len() > LIMIT || body.len() > LIMIT {
        return Err(fail("portable package exceeds the object size limit"));
    }
    let view: Interface = serde_json::from_str(api).map_err(|e| Problem::input(&header, e))?;
    if view.format != FORMAT {
        return Err(fail("unsupported module interface format"));
    }
    if view.target != "native" && view.target != TARGET && view.target != bridge::TARGET {
        return Err(fail("incompatible library target"));
    }
    if view.target == TARGET && view.abi != ABI {
        return Err(fail("incompatible library ABI"));
    }
    if view.target == TARGET && view.compiler != COMPILER {
        return Err(fail("incompatible compiler version"));
    }
    if !super::names::identifier(&view.package) || view.package == "std" {
        return Err(fail("invalid library name"));
    }
    let version = view
        .version
        .parse::<semver::Version>()
        .map_err(|e| Problem::input(&header, e))?;
    if view.implementation_sha256 != digest(body) {
        return Err(fail("library implementation checksum mismatch"));
    }
    let object = if view.target == "native" {
        sdk::verify(&view, body).map_err(|e| Problem::input(&binary, e))?;
        Payload::Zlib
    } else if view.target == bridge::TARGET {
        let plan = bridge::Plan::parse(body).map_err(|e| Problem::input(&binary, e))?;
        if plan.interface(body) != view {
            return Err(fail("foreign interface does not match its binding plan"));
        }
        Payload::Bridge(plan)
    } else {
        let object: Object = serde_json::from_str(body).map_err(|e| Problem::input(&binary, e))?;
        if object.contract_sha256 != view.contracts() {
            return Err(fail("stale public contract for library implementation"));
        }
        if object.modules.is_empty()
            || object.modules.len() > 256
            || object.modules.len() * api.len() > LIMIT * 4
            || object.modules.iter().collect::<BTreeSet<_>>().len() != object.modules.len()
            || object.modules.iter().any(|m| {
                !m.is_empty()
                    && (m.split('.').count() > 64 || !m.split('.').all(super::names::identifier))
            })
        {
            return Err(fail("invalid library module table"));
        }
        Payload::Portable(object)
    };
    let name = view.package.clone();
    let locations = locations(api, &view.symbols);
    let bundle = Arc::new(Bundle {
        view,
        object,
        locations,
    });
    let modules = match &bundle.object {
        Payload::Portable(o) => o.modules.as_slice(),
        Payload::Zlib | Payload::Bridge(_) => &[String::new()],
    };
    let sources = modules
        .iter()
        .map(|module| Source {
            path: header.clone(),
            package: name.clone(),
            module: module.clone(),
            base: 0,
            text: api.to_owned(),
            bundle: Some(bundle.clone()),
        })
        .collect();
    let package = manifest::Package::compiled(dir, version, digest(api));
    let mut probe = Project {
        root: dir.to_owned(),
        name: name.clone(),
        packages: BTreeMap::from([(name.clone(), package)]),
        inputs: None,
        locked: None,
        sources,
    };
    probe.rebase();
    let (index, checked) = probe.checked_index(None)?;
    if public(&index) != bundle.view.symbols {
        return Err(fail(
            "public interface does not match checked library declarations",
        ));
    }
    if let Payload::Portable(object) = &bundle.object {
        let verified = crate::stack::run(true, || pil::Code::compile(&index, &checked))
            .map_err(|e| probe.problem(e))?;
        if verified != object.code {
            return Err(Problem::input(
                &binary,
                "invalid portable PIL instruction or type",
            ));
        }
    }
    Ok(Loaded {
        name: name.clone(),
        package: probe.packages.remove(&name).unwrap(),
        sources: probe.sources,
    })
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Foreign {
    pub operation: String,
    pub symbol: String,
    pub abi: String,
    pub plan_sha256: String,
}

impl Bundle {
    pub(super) fn implementation_digest(&self) -> &str {
        &self.view.implementation_sha256
    }

    pub(super) fn foreign(&self, name: &str) -> Option<Foreign> {
        let Payload::Bridge(plan) = &self.object else {
            return None;
        };
        plan.description(&self.view, name.rsplit('.').next()?)
    }

    pub(super) fn document(&self, key: &str) -> super::docs::Documentation {
        let Some(public) = self.view.symbols.get(key) else {
            return Default::default();
        };
        super::docs::Documentation {
            text: public.documentation.clone(),
            members: public
                .member_documentation
                .iter()
                .map(|(k, v)| (k.clone(), (Visibility::Public, v.clone())))
                .collect(),
        }
    }
}

// Find the real bytes of public keys in validated JSON. Whitespace and
// declaration order do not affect symbol resolution. Escaped quotes in
// documentation cannot introduce a false key.
fn locations(api: &str, symbols: &Symbols) -> BTreeMap<String, Span> {
    let mut result = BTreeMap::new();
    let mut chars = api.char_indices();
    while let Some((i, ch)) = chars.next() {
        if ch != '"' {
            continue;
        }
        while let Some((end, ch)) = chars.next() {
            if ch == '\\' {
                chars.next();
                continue;
            }
            if ch != '"' {
                continue;
            }
            let key = &api[i + 1..end];
            if symbols.contains_key(key) && api[end + 1..].trim_start().starts_with(':') {
                let start = i + 1 + key.rfind('.').map_or(0, |dot| dot + 1);
                result.insert(key.to_string(), Span { start, end });
            }
            break;
        }
    }
    result
}
