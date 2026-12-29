//! Extra exports are confined to the in-memory test module. Each test
//! receives fresh Wasm globals and memory. No invocation runs _start.
use super::{Problem, Project, Result};
use crate::{Code, ast, ir, wasm};
use serde::Serialize;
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
                    Code::TYPE,
                    "expected a pure 'fn test_name() -> Bool' without parameters or failures",
                )));
            }
            tests.push((i, f.name.text.as_str()));
        }
        if tests.is_empty() {
            return Ok(vec![]);
        }
        let bytes = wasm::emit_with_tests(checked, false, &tests);
        let engine = Engine::default();
        let fail = |error: Error| Problem::input(&self.root, error);
        let module = Module::new(&engine, &bytes[..]).map_err(fail)?;
        let mut linker = Linker::<()>::new(&engine);
        linker
            .func_wrap(
                "panda",
                "print",
                |_: i64| -> std::result::Result<(), Error> {
                    Err(Error::new("unexpected Console effect in a pure test"))
                },
            )
            .map_err(|e| Problem::input(&self.root, e))?;
        let mut results = vec![];
        for (_, name) in tests {
            let mut store = Store::new(&engine, ());
            let instance = linker
                .instantiate(&mut store, &module)
                .map_err(fail)?
                .ensure_no_start(&mut store)
                .map_err(|e| Problem::input(&self.root, e))?;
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
}
