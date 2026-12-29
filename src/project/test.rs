//! Each case gets fresh Wasm state. The runner supplies the assertion import
//! only to test modules. No invocation runs the application entry.
use super::{Problem, Project, Result};
use crate::{Code, Span, ast, ir, wasm};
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
    pub location: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_location: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Project {
    pub fn test(&self) -> Result<Vec<Test>> {
        let linked = self.link().map_err(|e| self.problem(e))?;
        let checked = self.lower(&linked, true).map_err(|e| self.problem(e))?;
        self.test_checked(&linked.module, &checked)
    }

    pub(super) fn test_checked(
        &self,
        module: &ast::Module,
        checked: &ir::Module,
    ) -> Result<Vec<Test>> {
        let mut tests = vec![];
        for (i, f) in module.functions.iter().enumerate() {
            if !f.test_entry() || self.locate(f.name.span).0.package != self.name {
                continue;
            }
            if !f.generics.is_empty()
                || !f.params.is_empty()
                || f.result != ast::Type::Unit
                || !f.fails.is_empty()
                || !f.effects.is_empty()
            {
                let at = if f.result != ast::Type::Unit {
                    f.result_span.unwrap_or(f.name.span)
                } else {
                    f.params.first().map_or(f.name.span, |p| p.name.span)
                };
                return Err(self.problem(at.issue(
                    Code::TEST_SIGNATURE,
                    "expected a pure 'fn test_name()' returning Unit with no parameters or failures, use assert for checks",
                )));
            }
            tests.push((i, f.name.text.as_str()));
        }
        if tests.is_empty() {
            return Ok(vec![]);
        }
        let bytes = wasm::emit_with_tests(checked, false, &tests);
        let results = run_tests(&self.root, &bytes, &tests)?;
        Ok(tests
            .into_iter()
            .zip(results)
            .map(|((i, name), case)| {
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
                    kind: "unit",
                    status,
                    passed: status == "passed",
                    assertions: case.assertions,
                    location: self.location(module.functions[i].name.span),
                    failure_location,
                    expression,
                    error,
                }
            })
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
fn run_tests(root: &Path, bytes: &[u8], tests: &[(usize, &str)]) -> Result<Vec<Case>> {
    let fail = |error: Error| {
        let issue = Span { start: 0, end: 0 }.issue(Code::TEST_SETUP, error.to_string());
        Problem {
            rendered: issue.render(&root.to_string_lossy(), ""),
            diagnostic: issue.json(&root.to_string_lossy()),
        }
    };
    let mut config = wasmi::Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes).map_err(fail)?;
    let mut linker = crate::host::linker::<std::io::Empty, std::io::Sink>(&engine).map_err(fail)?;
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
    let mut results = vec![];
    for &(_, name) in tests {
        let mut store = Store::new(&engine, None);
        store.set_fuel(20_000_000).map_err(fail)?;
        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(fail)?
            .ensure_no_start(&mut store)
            .map_err(|e| fail(e.into()))?;
        let function = instance
            .get_typed_func::<(), ()>(&store, name)
            .map_err(fail)?;
        let result = function.call(&mut store, ());
        results.push(Case {
            result,
            assertions: assertions.swap(0, Ordering::Relaxed),
        });
    }
    Ok(results)
}

#[test]
fn invalid_test_modules_and_missing_exports_are_setup_errors() {
    for bytes in [&b"invalid"[..], b"\0asm\x01\0\0\0"] {
        let Err(problem) = run_tests(Path::new("demo"), bytes, &[(0, "demo.math.test_square")])
        else {
            panic!("invalid test host setup succeeded");
        };
        assert_eq!(problem.diagnostic["code"], "E1002");
        assert_eq!(problem.diagnostic["kind"], "test_setup_error");
        assert_eq!(problem.diagnostic["primary"]["file"], "demo");
        assert!(problem.rendered.contains("E1002"));
    }
}
