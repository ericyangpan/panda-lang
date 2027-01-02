//! Host requirements are observations of checked call edges, never extra
//! caller permissions. Closed views have a finite dispatch body. An opaque
//! requirement has no body and can only be bounded by its published ceiling.
use super::{
    Project,
    index::{Associated, Contract, Symbol},
};
use crate::{
    Span, ast, check,
    effects::{CAPABILITIES, Effects},
    ir::{self, Host, Kind, Target},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn external(host: Host) -> Option<(&'static str, &'static str)> {
    match host {
        Host::Standard(op) => op
            .contract()
            .effect
            .map(|effect| (op.contract().name, effect)),
        Host::CreateFile => Some(("std.fs.create", "FileSystem.Write")),
        Host::ReadFile => Some(("std.fs.read", "FileSystem.Read")),
        Host::ReadFileBytes => Some(("std.fs.read_bytes", "FileSystem.Read")),
        Host::NetworkRequest => Some(("std.net.request", "Network")),
        Host::ReadStdin => Some(("read_stdin", "Console")),
        Host::ReadLine => Some(("std.io.read_line", "Console")),
        Host::PrintInt | Host::PrintFloat | Host::PrintDecimal | Host::PrintText => {
            Some(("print", "Console"))
        }
        Host::Json
        | Host::DecimalArithmetic
        | Host::DecimalCompare
        | Host::DecimalToFloat
        | Host::DecimalToInt
        | Host::FloatToDecimal => None,
    }
}

struct Node {
    name: String,
    span: Span,
    implementation: bool,
    binding: Option<ir::Binding>,
    foreign: Option<super::pack::Foreign>,
    calls: Vec<(usize, Span)>,
    hosts: Vec<(&'static str, &'static str, Span)>,
    declared: Effects,
    ceiling: Effects,
}

#[derive(Default)]
pub(super) struct Graph {
    pub has_native_binding: bool,
    entry: Option<String>,
    links_zlib: bool,
    roots: BTreeMap<String, Vec<usize>>,
    nodes: Vec<Node>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Path {
    effect: String,
    via: Vec<String>,
    source: &'static str,
}

#[derive(Default)]
pub(super) struct Report {
    pub effects: Effects,
    paths: BTreeMap<Path, Vec<Span>>,
    native: BTreeSet<&'static str>,
    foreign: BTreeSet<super::pack::Foreign>,
    // Only an application entry can select a driver for its reachable operations.
    gui_authority: Option<Result<(), String>>,
}

impl Report {
    /// Only an entry reaching exactly the SDK's three checked operations may
    /// substitute the linked window driver for the ordinary process adapter.
    pub(super) fn check_window_driver(&self, links_zlib: bool) -> Result<(), String> {
        if links_zlib {
            return Err("this build also links the native zlib adapter".into());
        }
        if let Some(effect) = self.effects.iter().find(|e| *e != "Native") {
            return Err(format!("unsupported effect {effect}"));
        }
        if !self.effects.contains("Native") {
            return Err("missing Native effect".into());
        }
        if !self.native.is_empty() {
            return Err("unsupported native zlib adapter".into());
        }
        let mut required = BTreeSet::from(["open", "poll", "apply"]);
        for binding in &self.foreign {
            let name = &binding.operation;
            let Some(op) = name.strip_prefix("window_driver.") else {
                return Err(format!("unexpected binding {name}"));
            };
            if !required.remove(op) {
                return Err(format!("unexpected binding {name}"));
            }
            if binding.symbol != format!("panda_window_{op}") || binding.abi != "c-values-1" {
                return Err(format!("unexpected symbol or ABI for {name}"));
            }
        }
        if let Some(op) = required.first() {
            return Err(format!("missing binding window_driver.{op}"));
        }
        if self
            .foreign
            .iter()
            .any(|b| b.plan_sha256 != crate::llvm::WINDOW_PLAN)
        {
            return Err("window_driver plan digest does not match this compiler".into());
        }
        Ok(())
    }

    pub fn delta(&self, project: &Project, previous: &Self, baseline: &Project, data: &mut Value) {
        data["addedHostEffects"] = json!(
            self.effects
                .difference(&previous.effects)
                .collect::<Vec<_>>()
        );
        data["removedHostEffects"] = json!(
            previous
                .effects
                .difference(&self.effects)
                .collect::<Vec<_>>()
        );
        data["beforeHostRequirements"] = previous.json(baseline);
        data["afterHostRequirements"] = self.json(project);
    }

    pub fn json(&self, project: &Project) -> Value {
        let paths: Vec<_> = self
            .paths
            .iter()
            .map(|(p, spans)| {
                json!({
                    "effect":p.effect,"via":p.via,"source":p.source,
                    "locations":spans.iter().map(|s|project.location(*s)).collect::<Vec<_>>(),
                })
            })
            .collect();
        let mut data = json!({"effects":self.effects,"paths":paths});
        if !self.foreign.is_empty() {
            data["foreignBindings"] = json!(self.foreign);
        }
        if let Some(check) = &self.gui_authority {
            let gui = match check {
                Ok(()) => json!({
                    "eligible":true, "mode":"linkedWindowDriver", "target":"native", "platform":"macos",
                    "addressSpace":"shared", "osPermissions":"application", "grantFlag":null
                }),
                Err(reason) => json!({"eligible":false, "reason":reason}),
            };
            data["foreignExecution"] = json!({
                "default": {
                    "mode":"processAdapter", "grantFlag":"--allow-native",
                    "addressSpace":"separate", "osPermissions":"hostUser"
                },
                "gui":gui,
            });
        }
        if !self.native.is_empty() {
            data["nativeLibraries"] = json!([{
                "name":"zlib","target":"native","platforms":["macos","linux"],
                "version":">=1.2.9, <2","adapter":"panda-zlib-1","symbols":self.native,
            }]);
        }
        data
    }

    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.paths
            .keys()
            .map(|p| format!("  {} ({})  {}", p.effect, p.source, p.via.join(" -> ")))
            .chain(self.foreign.iter().map(|f| {
                format!(
                    "  {}  {}  {}  {}",
                    f.operation, f.symbol, f.abi, f.plan_sha256
                )
            }))
            .chain(self.gui_authority.iter().flat_map(|check| {
                let gui = match check {
                    Ok(()) => "  --target native --host gui  eligible for linked macOS window driver, shared application memory and permissions, no adapter grant".to_owned(),
                    Err(reason) => format!("  --target native --host gui  ineligible ({reason})"),
                };
                [
                    "  Default  process adapter via --allow-native, separate memory, host user permissions".to_owned(),
                    gui,
                ]
            }))
            .chain((!self.native.is_empty()).then(|| {
                format!(
                    "  native zlib >=1.2.9, <2 (macOS, Linux)  {}",
                    self.native.iter().copied().collect::<Vec<_>>().join(", ")
                )
            }))
    }

    /// Line numbers, byte offsets and file moves have no effect on authority.
    pub fn differs(&self, other: &Self) -> bool {
        self.native != other.native
            || self.foreign != other.foreign
            || self.gui_authority != other.gui_authority
            || self.paths.keys().ne(other.paths.keys())
    }

    pub fn has_native(&self) -> bool {
        !self.native.is_empty() || !self.foreign.is_empty()
    }
}

struct Visit {
    node: usize,
    location: Span,
    previous: Option<usize>,
    implementation: Option<usize>,
}

impl Graph {
    pub fn collect(
        project: &Project,
        source: &ast::Module,
        program: &mut ir::Module,
        symbols: &BTreeMap<String, Symbol>,
    ) -> Self {
        let mut g = Self {
            links_zlib: program.needs_zlib(),
            ..Self::default()
        };
        for (i, body) in program.functions.iter_mut().enumerate() {
            let decl = program.specializations.get(&i).copied().unwrap_or(i);
            let f = source.functions.get(decl);
            let name = f.map(check::key).unwrap_or_else(|| "<closure>".into());
            let span = f.map(|f| f.name.span).unwrap_or_else(|| body.body[0].span);
            if program.entry == Some(i) {
                g.entry = Some(name.clone());
            }
            let foreign = f.and_then(|f| {
                project
                    .locate(f.name.span)
                    .0
                    .bundle
                    .as_ref()?
                    .foreign(&name)
            });
            let mut node = Node {
                foreign,
                name,
                span,
                implementation: f.is_some_and(|f| f.implementation.is_some()),
                binding: f.and_then(|f| f.binding),
                calls: vec![],
                hosts: vec![],
                declared: Effects::new(),
                ceiling: Effects::new(),
            };
            if let Some(f) = f
                && i == decl
            {
                g.roots.insert(node.name.clone(), vec![i]);
                if let (Some(owner), Some(view)) = (&f.owner, &f.implementation) {
                    g.roots
                        .entry(format!("{} as {}", owner.text, view.text))
                        .or_default()
                        .push(i);
                }
            }
            for expr in &mut body.body {
                expr.visit_mut(&mut |e| {
                    if let Kind::Call { target, .. } = e.kind {
                        match target {
                            Target::Host(host) => {
                                if let Some((op, effect)) = external(host) {
                                    node.hosts.push((op, effect, e.span))
                                }
                            }
                            Target::Function(j) => node.calls.push((j, e.span)),
                            _ => {}
                        }
                    }
                });
            }
            let open = f.is_some_and(ast::Function::requirement) && node.calls.is_empty();
            for effect in &body.effects {
                if CAPABILITIES.contains(&effect.as_str()) {
                    node.declared.insert(effect.clone());
                } else if open {
                    let view = &f.unwrap().owner.as_ref().unwrap().text;
                    if let Some(projection) = effect.strip_prefix("$associated|") {
                        let item = projection.rsplit('.').next().unwrap();
                        if let Contract::Interface { associated, .. } = &symbols[view].contract
                            && let Some(Associated::Effects {
                                within: Some(bound),
                                ..
                            }) = associated.get(item)
                        {
                            node.ceiling.extend(bound.iter().cloned());
                        }
                    } else if let Some(Symbol {
                        contract: Contract::Interface { within, .. },
                        ..
                    }) = symbols.get(effect)
                    {
                        node.ceiling.extend(within.iter().cloned());
                    }
                }
            }
            g.has_native_binding |= node.binding.is_some() || node.foreign.is_some();
            g.nodes.push(node);
        }
        g
    }

    pub fn entry(&self) -> Option<Report> {
        self.report(self.entry.as_deref()?)
    }

    /// Include the implementations reached through specialized and closed
    /// dispatch, which can be absent from source-level call references.
    pub(super) fn reachable(&self, name: &str) -> BTreeSet<&str> {
        let mut work = self.roots.get(name).cloned().unwrap_or_default();
        let mut seen = BTreeSet::new();
        let mut names = BTreeSet::new();
        while let Some(i) = work.pop() {
            if seen.insert(i) {
                let node = &self.nodes[i];
                names.insert(node.name.as_str());
                work.extend(node.calls.iter().map(|&(target, _)| target));
            }
        }
        names
    }

    /// A shortest path per implementation and endpoint avoids infinite
    /// traces through recursion while retaining distinct capability routes.
    pub fn report(&self, id: &str) -> Option<Report> {
        let roots = self.roots.get(id)?;
        let mut queue = Vec::new();
        let mut visited = BTreeSet::new();
        let mut report = Report::default();
        let mut fallback = BTreeMap::new();
        for &i in roots {
            let node = &self.nodes[i];
            let implementation = node.implementation.then_some(i);
            visited.insert((i, implementation));
            queue.push(Visit {
                node: i,
                location: node.span,
                previous: None,
                implementation,
            });
        }
        let mut cursor = 0;
        while cursor < queue.len() {
            let i = cursor;
            cursor += 1;
            let visit = &queue[i];
            let node = &self.nodes[visit.node];
            if let Some(bridge) = &node.foreign {
                report.foreign.insert(bridge.clone());
            }
            if let Some(binding) = node.binding {
                report.native.extend(["zlibVersion", "zlibCompileFlags"]);
                match binding {
                    ir::Binding::Compress => report.native.extend(["compress2", "compressBound"]),
                    ir::Binding::Decompress => report.native.extend(["uncompress2"]),
                }
            }
            let route = visit.implementation;
            let mut record = |effect: &str, source, host| {
                let (p, spans) = self.trace(&queue, i, effect, source, host);
                report.effects.insert(p.effect.clone());
                report.paths.entry(p).or_insert(spans);
            };
            for &(op, effect, at) in &node.hosts {
                record(effect, "host", Some((op, at)))
            }
            for effect in &node.ceiling {
                record(effect, "ceiling", None)
            }
            for effect in &node.declared {
                // Leaf declarations remain requirements even on a platform
                // without a callable host implementation for that category.
                if node.hosts.iter().any(|h| h.1 == effect)
                    || node
                        .calls
                        .iter()
                        .any(|&(j, _)| self.nodes[j].declared.contains(effect))
                {
                    fallback.entry(effect).or_insert(i);
                } else {
                    record(effect, "declaration", None)
                }
            }
            for &(j, at) in &node.calls {
                let implementation = route.or_else(|| self.nodes[j].implementation.then_some(j));
                if visited.insert((j, implementation)) {
                    queue.push(Visit {
                        node: j,
                        location: at,
                        previous: Some(i),
                        implementation,
                    });
                }
            }
        }
        // A recursive cycle can forward a requirement without a leaf.
        for (effect, i) in fallback {
            if report.effects.insert(effect.clone()) {
                let (p, spans) = self.trace(&queue, i, effect, "declaration", None);
                report.paths.insert(p, spans);
            }
        }
        if !report.foreign.is_empty() && self.entry.as_deref() == Some(id) {
            report.gui_authority = Some(report.check_window_driver(self.links_zlib));
        }
        Some(report)
    }

    fn trace(
        &self,
        queue: &[Visit],
        mut i: usize,
        effect: &str,
        source: &'static str,
        host: Option<(&str, Span)>,
    ) -> (Path, Vec<Span>) {
        let mut via = vec![];
        let mut spans = vec![];
        loop {
            let current = &queue[i];
            let name = &self.nodes[current.node].name;
            if via.last() != Some(name) {
                via.push(name.clone());
                spans.push(current.location);
            }
            let Some(parent) = current.previous else {
                break;
            };
            i = parent;
        }
        via.reverse();
        spans.reverse();
        if let Some((name, at)) = host {
            via.push(name.to_owned());
            spans.push(at);
        }
        (
            Path {
                effect: effect.to_owned(),
                source,
                via,
            },
            spans,
        )
    }
}
