//! Extra exports are confined to the in-memory test module. Each test
//! receives fresh Wasm globals and memory. No invocation runs _start.
use super::{Problem, Project, Result};
use crate::{Code, Span, ast, ir, wasm};
use serde::Serialize;
use std::path::Path;
use wasmi::{Engine, Error, Linker, Module, Store};

#[derive(Serialize)]
pub struct Test {
    pub name: String,
    pub passed: bool,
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
            if f.owner.is_some()
                || self.locate(f.name.span).0.package != self.name
                || !f.name.text.rsplit('.').next().unwrap().starts_with("test_")
            {
                continue;
            }
            if !f.params.is_empty()
                || f.result != ast::Type::Bool
                || !f.fails.is_empty()
                || !f.effects.is_empty()
            {
                return Err(self.problem(f.name.span.issue(
                    Code::TEST_SIGNATURE,
                    "expected a pure 'fn test_name() -> Bool' without parameters or failures",
                )));
            }
            tests.push((i, f.name.text.as_str()));
        }
        if tests.is_empty() {
            return Ok(vec![]);
        }
        let bytes = wasm::emit_with_tests(checked, false, &tests);
        run_tests(&self.root, &bytes, &tests)
    }
}

// Errors building the test host belong to the suite. A trap during a call
// belongs to that individual test and leaves the remaining tests runnable.
fn run_tests(root: &Path, bytes: &[u8], tests: &[(usize, &str)]) -> Result<Vec<Test>> {
    let fail = |error: Error| {
        let issue = Span { start: 0, end: 0 }.issue(Code::TEST_SETUP, error.to_string());
        Problem {
            rendered: issue.render(&root.to_string_lossy(), ""),
            diagnostic: issue.json(&root.to_string_lossy()),
        }
    };
    let engine = Engine::default();
    let module = Module::new(&engine, bytes).map_err(fail)?;
    let mut linker = Linker::<()>::new(&engine);
    linker
        .func_wrap(
            "panda",
            "print",
            |_: i64| -> std::result::Result<(), Error> {
                Err(Error::new("unexpected Console effect in a pure test"))
            },
        )
        .map_err(|e| fail(e.into()))?;
    linker
        .func_wrap(
            "panda",
            "print_text",
            |_: i32, _: i32| -> std::result::Result<(), Error> {
                Err(Error::new("unexpected Console effect in a pure test"))
            },
        )
        .map_err(|e| fail(e.into()))?;
    let mut results = vec![];
    for &(_, name) in tests {
        let mut store = Store::new(&engine, ());
        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(fail)?
            .ensure_no_start(&mut store)
            .map_err(|e| fail(e.into()))?;
        let function = instance
            .get_typed_func::<(), i32>(&store, name)
            .map_err(fail)?;
        let result = function.call(&mut store, ());
        results.push(Test {
            name: name.to_owned(),
            passed: matches!(result, Ok(1)),
            error: result.err().map(|e| e.to_string()),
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
