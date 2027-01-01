//! Each case gets fresh Wasm state. The runner supplies the assertion import
//! only to test modules. No invocation runs the application entry.
mod property;
use super::{Problem, Project, Result};
use crate::{Code, Span, ast, ir, wasm};
use property::{Domain, Run};
use serde::Serialize;
use serde_json::Value;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use wasmi::{Engine, Error, Module, Store};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Test {
    pub name: String,
    pub kind: &'static str,
    pub status: &'static str,
    pub passed: bool,
    pub assertions: u64,
    pub case_count: usize,
    #[serde(flatten)]
    evidence: Option<property::Evidence>,
    #[serde(skip)]
    pub(super) span: Span,
    pub location: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_location: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Test {
    pub fn replay(&self) -> Option<&str> {
        self.evidence.as_ref()?.replay()
    }
}

pub enum TestMode {
    Generate(u64),
    Replay(String),
}

impl Default for TestMode {
    fn default() -> Self {
        Self::Generate(0)
    }
}

struct Plan<'a> {
    index: usize,
    name: &'a str,
    domains: Vec<Domain>,
}

impl Project {
    #[cfg(test)]
    pub(crate) fn audit_sources(&self) -> impl Iterator<Item = (&Path, &str, usize)> {
        self.sources
            .iter()
            .filter(|s| s.package == self.name)
            .map(|s| {
                (
                    s.path.strip_prefix(&self.root).unwrap(),
                    s.text.as_str(),
                    s.base,
                )
            })
    }

    pub fn test(&self) -> Result<Vec<Test>> {
        self.test_with(TestMode::default())
    }

    pub fn test_with(&self, mode: TestMode) -> Result<Vec<Test>> {
        let linked = self.link().map_err(|e| self.problem(e))?;
        let checked = self.lower(&linked, true).map_err(|e| self.problem(e))?;
        self.test_checked(linked.module, checked, mode)
    }

    pub(super) fn test_checked(
        &self,
        mut module: ast::Module,
        mut checked: ir::Module,
        mode: TestMode,
    ) -> Result<Vec<Test>> {
        let example_error = |error: crate::Diagnostic| {
            let mut issue = error
                .span
                .issue(
                    Code::EXAMPLE,
                    format!(
                        "invalid documentation example [{}]: {}",
                        error.code.0, error.message
                    ),
                )
                .with(serde_json::json!({"causeCode":error.code.0, "causeKind":error.code.1}));
            issue.related = error.related;
            self.problem(issue)
        };
        if self.add_examples(&mut module).map_err(example_error)? {
            let linked = super::link::Linked {
                module,
                unused_modules: Vec::new(),
                qualified_refs: Default::default(),
                interface_refs: Default::default(),
            };
            checked = self.lower(&linked, true).map_err(example_error)?;
            module = linked.module;
        }
        self.run_suite(&module, &checked, mode)
    }

    pub(super) fn run_suite(
        &self,
        module: &ast::Module,
        checked: &ir::Module,
        mode: TestMode,
    ) -> Result<Vec<Test>> {
        let mut tests = vec![];
        for (index, f) in module.functions.iter().enumerate() {
            if !f.test_entry() || self.locate(f.name.span).0.package != self.name {
                continue;
            }
            if !f.generics.is_empty()
                || f.result != ast::Type::Unit
                || !f.fails.is_empty()
                || !f.effects.is_empty()
            {
                return Err(self.problem(f.result_span.unwrap_or(f.name.span).issue(
                    Code::TEST_SIGNATURE,
                    "expected a pure, non-generic test returning Unit without escaping failures, use assert for checks",
                )));
            }
            let domains = f
                .params
                .iter()
                .map(|p| match (p.access, &p.ty) {
                    (ast::Access::Value, ast::Type::Bool) => Ok(Domain::Bool),
                    (ast::Access::Value, ast::Type::Int) => Ok(Domain::Int),
                    _ => Err(self.problem(p.name.span.issue(
                        Code::TEST_SIGNATURE,
                        "property parameters must be immutable Int or Bool values",
                    ))),
                })
                .collect::<Result<_>>()?;
            tests.push(Plan {
                index,
                name: &f.name.text,
                domains,
            });
        }
        let (seed, input) = match mode {
            TestMode::Generate(seed) => (seed, None),
            TestMode::Replay(token) => {
                let fail = || {
                    setup(
                        &self.root,
                        "expected a property name and exact arguments, for example demo.test_sign=10,false",
                    )
                };
                let (name, raw) = token.split_once('=').ok_or_else(fail)?;
                tests.retain(|p| p.name == name);
                let plan = tests.first().ok_or_else(fail)?;
                let values = property::replay(&plan.domains, raw).ok_or_else(fail)?;
                (0, Some(values))
            }
        };
        if tests.is_empty() {
            return Ok(vec![]);
        }
        let exports: Vec<_> = tests.iter().map(|t| (t.index, t.name)).collect();
        checked.require_wasm().map_err(|e| self.problem(e))?;
        let bytes = crate::stack::run(checked.deep, || {
            Ok(wasm::emit_with_tests(checked, false, &exports))
        })
        .map_err(|e| self.problem(e))?;
        let results = run_tests(&self.root, &bytes, &tests, seed, input.as_deref())?;
        Ok(tests
            .into_iter()
            .zip(results)
            .map(
                |(
                    Plan { index: i, name, .. },
                    Run {
                        case,
                        count,
                        evidence,
                    },
                )| {
                    let mut expression = None;
                    let (status, error, failure_location) = match case.result {
                        Ok(()) if case.assertions > 0 => ("passed", None, None),
                        Ok(()) => ("unchecked", Some("no assertion executed".into()), None),
                        Err(e) => match e.downcast_ref::<FailedAssertion>() {
                            Some(FailedAssertion(at)) => {
                                let (file, local) = self.locate(*at);
                                expression = Some(file.text[local.start..local.end].to_owned());
                                (
                                    "assertionFailed",
                                    Some(format!("assertion failed at {}", self.describe(*at))),
                                    Some(self.location(*at)),
                                )
                            }
                            None => ("trap", Some(e.to_string()), None),
                        },
                    };
                    Test {
                        name: name.to_owned(),
                        kind: if module.functions[i].documentation_test() {
                            "documentation"
                        } else if evidence.is_some() {
                            "property"
                        } else {
                            "unit"
                        },
                        case_count: count,
                        evidence,
                        status,
                        passed: status == "passed",
                        assertions: case.assertions,
                        span: module.functions[i].name.span,
                        location: self.location(module.functions[i].name.span),
                        failure_location,
                        expression,
                        error,
                    }
                },
            )
            .collect())
    }
}

#[derive(Debug)]
struct FailedAssertion(Span);

impl std::fmt::Display for FailedAssertion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("assertion failed")
    }
}

impl wasmi::core::HostError for FailedAssertion {}

struct Case {
    assertions: u64,
    result: std::result::Result<(), Error>,
}

// Setup errors affect the suite. A failed assertion or a trap ends only the
// current case and never enters the program's recoverable failure channel.
fn setup(root: &Path, message: &str) -> Problem {
    let issue = Span { start: 0, end: 0 }.issue(Code::TEST_SETUP, message);
    Problem {
        rendered: issue.render(&root.to_string_lossy(), ""),
        diagnostic: issue.json(&root.to_string_lossy()),
    }
}

fn run_tests(
    root: &Path,
    bytes: &[u8],
    tests: &[Plan],
    seed: u64,
    input: Option<&[i64]>,
) -> Result<Vec<Run>> {
    let fail = |error: Error| setup(root, &error.to_string());
    let mut config = wasmi::Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes).map_err(fail)?;
    let mut linker =
        crate::host::linker::<std::io::Empty, std::io::Sink>(&engine, Default::default())
            .map_err(fail)?;
    let assertions = Arc::new(AtomicU64::new(0));
    let count = assertions.clone();
    linker
        .func_wrap(
            "panda.test",
            "assert",
            move |ok: i32, start: i64, end: i64| {
                count.fetch_add(1, Ordering::Relaxed);
                if ok != 0 {
                    Ok(())
                } else {
                    Err(Error::host(FailedAssertion(Span {
                        start: start as usize,
                        end: end as usize,
                    })))
                }
            },
        )
        .map_err(|e| fail(e.into()))?;
    tests
        .iter()
        .map(|plan| {
            property::execute(plan.name, &plan.domains, seed, input, |values| {
                let mut store = Store::new(&engine, None);
                store.set_fuel(20_000_000).map_err(fail)?;
                let instance = linker
                    .instantiate(&mut store, &module)
                    .map_err(fail)?
                    .ensure_no_start(&mut store)
                    .map_err(|e| fail(e.into()))?;
                let function = instance
                    .get_func(&store, plan.name)
                    .ok_or_else(|| setup(root, "missing test export"))?;
                let args = property::wasm_args(&plan.domains, values);
                let result = function.call(&mut store, &args, &mut []);
                #[cfg(test)]
                crate::sdk_audit::record(plan.name, &instance, &store);
                Ok(Case {
                    result,
                    assertions: assertions.swap(0, Ordering::Relaxed),
                })
            })
        })
        .collect()
}

#[test]
fn invalid_test_modules_and_missing_exports_are_setup_errors() {
    for bytes in [&b"invalid"[..], b"\0asm\x01\0\0\0"] {
        let Err(problem) = run_tests(
            Path::new("demo"),
            bytes,
            &[Plan {
                index: 0,
                name: "demo.math.test_square",
                domains: vec![],
            }],
            0,
            None,
        ) else {
            panic!("invalid test host setup succeeded");
        };
        assert_eq!(problem.diagnostic["code"], "E1002");
        assert_eq!(problem.diagnostic["kind"], "test_setup_error");
        assert_eq!(problem.diagnostic["primary"]["file"], "demo");
        assert!(problem.rendered.contains("E1002"));
    }
}
