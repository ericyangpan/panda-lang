//! Test-only compiler driver for tools/check-sdk.py. Keep the denominator
//! independent of linking, specialization, and the selected fixtures.
use crate::{
    Span, ast, diagnostic, parser,
    project::{Lock, Project, TestMode},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use wasm_encoder::{
    ConstExpr, ExportKind, ExportSection, GlobalSection, GlobalType, InstructionSink,
};

// One test process builds either the original or one source mutant. The
// compiler can use scoped worker threads, so they must see the same run.
enum Run {
    Coverage(Box<Index>),
    Mutant {
        original: String,
        replacement: String,
    },
}

static RUN: OnceLock<Run> = OnceLock::new();

#[derive(Serialize)]
struct Site {
    file: String,
    function: String,
    line: usize,
    byte: usize,
    kind: String,
}

#[derive(Default)]
struct Index {
    files: Vec<String>,
    sites: Vec<Site>,
    // Compiled-in sources still have to match the on-disk version used
    // for counting, including any feature branches absent from the corpus.
    sources: HashMap<String, usize>,
    at: HashMap<usize, Vec<u32>>,
    decisions: HashMap<usize, [u32; 2]>,
    package_hits: Mutex<BTreeMap<String, BTreeSet<usize>>>,
}

// SDK expressions must be distinguishable from user code, even when they
// would ordinarily share an identical source anchor.
const BASE: usize = usize::MAX / 2;

impl Index {
    fn add(&mut self, file: &str, source: &str, base: usize, project: bool) {
        self.files.push(file.to_owned());
        let sdk = parser::parse_at(source, base, project).unwrap().module;
        let mut starts = vec![base];
        starts.extend(
            source
                .match_indices('\n')
                .map(|(offset, _)| base + offset + 1),
        );
        let mut lines = BTreeMap::new();
        for f in sdk.functions.into_iter().filter(|f| !f.test_entry()) {
            let mut site = |pos: usize, kind: &str| {
                let line = starts.partition_point(|&start| start <= pos);
                let byte = pos - starts[line - 1] + 1;
                let mut push = || {
                    self.sites.push(Site {
                        file: file.into(),
                        function: f.name.text.clone(),
                        line,
                        byte: if kind == "line" { 1 } else { byte },
                        kind: kind.into(),
                    });
                    u32::try_from(self.sites.len() - 1).unwrap()
                };
                if kind == "line" {
                    *lines.entry(line).or_insert_with(push)
                } else {
                    push()
                }
            };
            for expr in &f.body {
                expr.visit(&mut |e| {
                    let pos = e.span.start;
                    self.at.entry(pos).or_default().push(site(pos, "line"));
                    let (yes, no) = match &e.kind {
                        ast::Kind::If { .. } => match &source[pos - base..e.span.end - base] {
                            "and" => ("and.right", "and.short"),
                            "or" => ("or.short", "or.right"),
                            "if" => ("if.then", "if.else"),
                            other => panic!("unknown condition: {other}"),
                        },
                        ast::Kind::Loop { control, .. } => match control {
                            ast::Loop::For(..) => ("for.body", "for.end"),
                            ast::Loop::While(_) => ("while.body", "while.end"),
                            ast::Loop::Forever => return,
                        },
                        ast::Kind::Try(_) => ("try.success", "try.propagate"),
                        ast::Kind::Switch { arms, .. } => {
                            for (pattern, body) in arms {
                                let id = site(pattern.name.span.start, "match.arm");
                                self.at.entry(body[0].span.start).or_default().push(id);
                            }
                            return;
                        }
                        _ => return,
                    };
                    let ids = [site(pos, yes), site(pos, no)];
                    assert!(self.decisions.insert(pos, ids).is_none());
                });
            }
        }
    }

    fn load(package: Option<&Project>) -> Self {
        let mut paths: Vec<_> = fs::read_dir("sdk/std")
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "panda"))
            .filter(|p| !p.to_str().unwrap().ends_with("_test.panda"))
            .collect();
        paths.sort();
        let mut index = Self::default();
        let mut base = BASE;
        for path in paths {
            let name = path.file_name().unwrap().to_str().unwrap();
            let text = fs::read_to_string(&path).unwrap();
            if package.is_none() {
                index.add(name, &text, base, false);
            }
            let next = base + text.len() + 1;
            assert!(index.sources.insert(text, base).is_none());
            base = next;
        }
        if let Some(project) = package {
            for (path, text, start) in project.audit_sources() {
                let file = path.to_str().unwrap().replace('\\', "/");
                if !file.ends_with("_test.panda") {
                    index.add(&file, text, start, true);
                }
            }
        }
        for ids in index.at.values_mut() {
            ids.sort_unstable();
            ids.dedup();
        }
        index
    }
}

fn index() -> Option<&'static Index> {
    if let Run::Coverage(index) = RUN.get()? {
        Some(index)
    } else {
        None
    }
}

pub fn enabled() -> bool {
    index().is_some()
}

pub fn parse(source: &str, anchor: Span) -> Option<diagnostic::Result<ast::Module>> {
    match RUN.get()? {
        Run::Coverage(index) => {
            let base = index.sources[source];
            Some(parser::parse_at(source, base, false).map(|u| u.module))
        }
        Run::Mutant {
            original,
            replacement,
        } if source == original => {
            Some(parser::parse_mapped(replacement, false, |_| anchor).map(|u| u.module))
        }
        _ => None,
    }
}

// Bundled ordering methods remain owned by the module that linked them.
pub fn inherit_origin(module: &mut ast::Module, source: &str, anchor: Span) {
    if let Some(index) = index()
        && let Some((_, owner)) = module.origins.range(..=anchor.start).next_back()
    {
        module.origins.insert(index.sources[source], owner.clone());
    }
}

pub fn globals(section: &mut GlobalSection, exports: &mut ExportSection, ty: GlobalType) {
    let Some(index) = index() else { return };
    assert_eq!(section.len(), 1);
    for id in 0..index.sites.len() {
        exports.export(&format!("sdk.{id}"), ExportKind::Global, section.len());
        section.global(ty, &ConstExpr::i32_const(0));
    }
}

pub fn outcome(w: &mut InstructionSink<'_>, at: Span, first: bool) {
    if let Some(index) = index()
        && let Some(ids) = index.decisions.get(&at.start)
    {
        w.i32_const(1).global_set(ids[usize::from(!first)] + 1);
    }
}

pub fn mark(w: &mut InstructionSink<'_>, at: Span) {
    let Some(index) = index() else { return };
    if let Some(ids) = index.at.get(&at.start) {
        for &id in ids {
            w.i32_const(1).global_set(id + 1);
        }
    }
}

// Each embedded case gets fresh Wasm globals. Merge all generated inputs
// under their test name before the runner releases the instance.
pub fn record<T>(name: &str, instance: &wasmi::Instance, store: &wasmi::Store<T>) {
    let Some(index) = index() else { return };
    let mut all = index.package_hits.lock().unwrap();
    let hits = all.entry(name.to_owned()).or_default();
    for id in 0..index.sites.len() {
        let probe = instance.get_global(store, &format!("sdk.{id}")).unwrap();
        if probe.get(store).i32() == Some(1) {
            hits.insert(id);
        }
    }
}

fn package_tests(project: &Project, seed: u64) -> Vec<serde_json::Value> {
    let tests = project.test_with(TestMode::Generate(seed)).unwrap();
    assert!(!tests.is_empty(), "package contains no tests");
    tests
        .into_iter()
        .map(|test| {
            assert!(test.passed, "{}: {:?}", test.name, test.error);
            serde_json::json!({
                "name": test.name, "kind": test.kind, "cases": test.case_count,
                "assertions": test.assertions
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Mutation {
    file: PathBuf,
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct Request {
    programs: Vec<PathBuf>,
    mutation: Option<Mutation>,
    package: Option<PathBuf>,
    #[serde(default)]
    seed: u64,
}

fn build(path: &Path) -> Result<Vec<u8>, String> {
    if path.is_dir() {
        Project::open(path, Lock::Locked)
            .and_then(|project| project.compile(false, true))
            .map_err(|e| e.rendered)
    } else {
        crate::compile(&fs::read_to_string(path).unwrap()).map_err(|e| e.message)
    }
}

#[test]
fn emit() {
    let Some(dir) = std::env::var_os("PANDA_SDK_WORK") else {
        // Ordinary test builds must also keep probes out of normal output.
        let bytes = crate::compile("use std.math\nfn main()\n  discard math.min(0, 1)").unwrap();
        let module = wasmi::Module::new(&wasmi::Engine::default(), bytes.as_slice()).unwrap();
        assert!(module.exports().all(|e| !e.name().starts_with("sdk.")));
        return;
    };
    let dir = PathBuf::from(dir);
    let request: Request =
        serde_json::from_slice(&fs::read(dir.join("request.json")).unwrap()).unwrap();
    let package = request.package.map(|path| {
        let project = Project::open(&path, Lock::Locked).unwrap();
        let baseline = package_tests(&project, request.seed);
        (project, baseline)
    });
    let run = if let Some(m) = request.mutation {
        let original = fs::read_to_string(m.file).unwrap();
        assert_eq!(original.matches(&m.from).count(), 1);
        let replacement = original.replacen(&m.from, &m.to, 1);
        assert_ne!(replacement, original);
        Run::Mutant {
            original,
            replacement,
        }
    } else {
        let index = Index::load(package.as_ref().map(|(project, _)| project));
        fs::write(
            dir.join("sites.json"),
            serde_json::to_vec(&(&index.files, &index.sites)).unwrap(),
        )
        .unwrap();
        Run::Coverage(Box::new(index))
    };
    assert!(RUN.set(run).is_ok());
    if let Some((project, baseline)) = package {
        assert_eq!(package_tests(&project, request.seed), baseline);
        let hits = index().unwrap().package_hits.lock().unwrap();
        let report = serde_json::json!({
            "name": project.name(), "tests": baseline, "hits": &*hits
        });
        fs::write(dir.join("package.json"), report.to_string()).unwrap();
        return;
    }
    for (i, path) in request.programs.iter().enumerate() {
        match build(path) {
            Ok(wasm) => fs::write(dir.join(format!("{i}.wasm")), wasm).unwrap(),
            Err(problem) => {
                fs::write(
                    dir.join("error.json"),
                    serde_json::json!({
                        "index": i, "message": problem
                    })
                    .to_string(),
                )
                .unwrap();
                return;
            }
        }
    }
}

#[test]
fn decisions_count_both_exits_even_for_implicit_else_and_short_circuit() {
    let mut index = Index::default();
    let src = "fn inspect(_ rows: Array[Int])\n  for item in rows\n    if item < 1 or item > 2\n      break\n";
    index.add("demo.panda", src, BASE, false);
    let kinds: Vec<_> = index
        .sites
        .iter()
        .filter(|s| s.kind != "line")
        .map(|s| s.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "for.body", "for.end", "if.then", "if.else", "or.short", "or.right"
        ]
    );
    assert_eq!(index.sites.len() - kinds.len(), 3);
}
