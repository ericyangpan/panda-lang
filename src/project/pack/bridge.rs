//! A foreign package can describe value conversions, never an executable,
//! compiler options or a trust decision. Reconstruct the entire public API
//! and every checked wrapper from the same validated operation table.
use super::*;
use crate::{
    ast::{self as a, Kind as K, Name, Type},
    parser::Unit,
};
use serde_json::json;
use std::fmt::Write;

pub(super) const TARGET: &str = "panda-bridge";
const ABI: &str = "c-values-1";
const COMPILER: &str = "panda-bridge-1";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    format: u32,
    package: String,
    version: String,
    abi: String,
    operations: Vec<Operation>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    name: String,
    symbol: String,
    mode: Mode,
    parameters: Vec<Parameter>,
    returns: Lane,
}
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Direct,
    Status,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameter {
    label: String,
    #[serde(default, rename = "labelRequired")]
    label_required: bool,
    #[serde(rename = "type")]
    ty: Lane,
}
#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq)]
enum Lane {
    Int,
    String,
    Unit,
}
impl Lane {
    fn ty(self) -> Type {
        match self {
            Self::Int => Type::Int,
            Self::String => Type::Text,
            Self::Unit => Type::Unit,
        }
    }
}

impl Plan {
    pub(super) fn parse(body: &str) -> std::result::Result<Self, String> {
        let p: Self =
            serde_json::from_str(body).map_err(|e| format!("invalid binding declaration: {e}"))?;
        let valid = |s: &str| {
            s.len() <= 64 && super::super::names::identifier(s) && !crate::parser::reserved(s)
        };
        if p.format != 1
            || p.abi != ABI
            || !valid(&p.package)
            || p.package == "std"
            || p.version.parse::<semver::Version>().is_err()
        {
            return Err(
                "expected binding format 1, c-values-1, a package name and semantic version".into(),
            );
        }
        if p.operations.is_empty() || p.operations.len() > 128 {
            return Err("expected 1 through 128 foreign operations".into());
        }
        let mut names = BTreeSet::new();
        let mut symbols = BTreeSet::new();
        for op in &p.operations {
            if !valid(&op.name)
                || op.name.starts_with("test_")
                || op.name == "main"
                || !names.insert(&op.name)
            {
                return Err("invalid or duplicate foreign operation name".into());
            }
            if op.symbol.len() > 96
                || !op
                    .symbol
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphabetic)
                || !op
                    .symbol
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || op.symbol == "main"
                || !symbols.insert(&op.symbol)
            {
                return Err("expected a distinct C identifier for each symbol".into());
            }
            if op.parameters.len() > 16 || op.mode == Mode::Direct && op.returns != Lane::Int {
                return Err(
                    "expected at most 16 parameters and an Int result for direct returns".into(),
                );
            }
            let mut labels = BTreeSet::new();
            let mut named = false;
            for param in &op.parameters {
                if param.ty == Lane::Unit
                    || !valid(&param.label)
                    || param.label == "_"
                    || !labels.insert(&param.label)
                    || named && !param.label_required
                {
                    return Err(
                        "expected Int or String parameters with distinct labels and a label-required suffix".into(),
                    );
                }
                named |= param.label_required;
            }
        }
        Ok(p)
    }

    pub(super) fn description(&self, view: &Interface, operation: &str) -> Option<Foreign> {
        let op = self.operations.iter().find(|op| op.name == operation)?;
        Some(Foreign {
            operation: format!("{}.{}", self.package, op.name),
            symbol: op.symbol.clone(),
            abi: self.abi.clone(),
            plan_sha256: view.implementation_sha256.clone(),
        })
    }

    pub(super) fn interface(&self, body: &str) -> Interface {
        let mut symbols = Symbols::new();
        for op in &self.operations {
            let parameters: Vec<_> = op
                .parameters
                .iter()
                .map(|p| json!({"name":p.label,"type":p.ty,"access":"value","labelRequired":p.label_required}))
                .collect();
            symbols.insert(
                format!("{}.{}", self.package, op.name),
                Public {
                    contract: json!({"kind":"function","parameters":parameters,"returns":op.returns,
                        "fails":["NativeError"],"effects":["Native"]}),
                    host_effects: BTreeSet::from(["Native".to_owned()]),
                    documentation: String::new(),
                    member_documentation: BTreeMap::new(),
                },
            );
        }
        Interface {
            format: FORMAT,
            target: TARGET.to_owned(),
            abi: ABI.to_owned(),
            compiler: COMPILER.to_owned(),
            package: self.package.clone(),
            version: self.version.clone(),
            implementation_sha256: digest(body),
            symbols,
        }
    }

    pub(super) fn unit(
        &self,
        identity: &str,
        span: impl Fn(&str) -> crate::diagnostic::Result<Span>,
    ) -> crate::diagnostic::Result<Unit> {
        let mut module = a::Module::default();
        for op in &self.operations {
            let at = span(&op.name)?;
            let name = |s: &str| Name {
                text: s.into(),
                span: at,
            };
            let expr = |kind| a::Expr { kind, span: at };
            let call = |target: &str, effect: bool, values: Vec<a::Expr>| {
                expr(K::Call {
                    name: name(target),
                    receiver: None,
                    type_args: vec![],
                    marker: effect.then_some(at),
                    end: at.end,
                    chain_end: None,
                    args: values
                        .into_iter()
                        .map(|value| a::Argument {
                            value,
                            label: None,
                            start: at.start,
                            range_end: false,
                            marker: None,
                        })
                        .collect(),
                })
            };
            let mut params = vec![];
            let mut values = vec![];
            for (i, p) in op.parameters.iter().enumerate() {
                let internal = name(&format!("$arg{i}"));
                let value = expr(K::Name(internal.clone()));
                values.push(if p.ty == Lane::Int {
                    call("std.text.from_int", false, vec![value])
                } else {
                    value
                });
                params.push(a::Parameter {
                    label: Some(name(&p.label)),
                    label_required: p.label_required,
                    default: None,
                    access: a::Access::Value,
                    name: internal,
                    ty: p.ty.ty(),
                });
            }
            let target = if op.returns == Lane::Int {
                "std.ffi.int"
            } else {
                "std.ffi.string"
            };
            let operation = call(
                target,
                true,
                vec![
                    expr(K::Text(identity.into())),
                    expr(K::Text(op.name.clone())),
                    expr(K::Elements(values)),
                ],
            );
            let result = expr(K::Try(Box::new(operation)));
            let tail = if op.returns == Lane::Unit {
                expr(K::Discard(Box::new(result)))
            } else {
                result
            };
            module.access.insert(at.start, Visibility::Public);
            module.functions.push(a::Function {
                name: name(&op.name),
                binding: None,
                owner_parameters: 0,
                owner: None,
                implementation: None,
                generics: vec![],
                bounds: BTreeMap::new(),
                params,
                result: op.returns.ty(),
                result_span: Some(at),
                fails: vec![name("NativeError")],
                effects: vec![name("Native")],
                forbids: vec![],
                body: vec![tail],
            });
        }
        Ok(Unit {
            module,
            imports: vec![],
        })
    }
}

pub fn bind(input: &Path, destination: &Path) -> Result<()> {
    use super::super::files::Revision;
    if input.extension().is_none_or(|ext| ext != "pandao") {
        return Err(Problem::input(input, "expected a .pandao binding plan"));
    }
    let revision = Revision::bounded(input, 1024 * 1024)?;
    let body = &revision.text;
    let plan = Plan::parse(body).map_err(|e| Problem::input(input, e))?;
    let view = plan.interface(body);
    let api = serde_json::to_string_pretty(&view).map_err(|e| Problem::input(input, e))? + "\n";
    let adapter = plan.adapter(&view.implementation_sha256);
    paths::check_parents(destination)?;
    paths::entry(destination)?;
    layout::check_destination(destination)?;
    output::check_filename(destination)?;
    read(destination, &api, body)?;
    let mut dirs = CreatedDirectories::default();
    let created = dirs
        .create(destination)
        .map_err(|e| Problem::input(destination, e))?;
    let texts = [(OBJECT, body), (INTERFACE, &api), ("adapter.c", &adapter)];
    let files = texts.each_ref().map(|(name, _)| destination.join(name));
    let changes: Vec<_> = files
        .iter()
        .zip(texts)
        .map(|(path, (_, text))| Change {
            path,
            original: None,
            text,
        })
        .collect();
    Batch {
        changes: &changes,
        inputs: None,
    }
    .install(|| {
        layout::check_destination(destination)?;
        revision.snapshot.verify(input)?;
        if identity(destination)? != *created {
            return Err(Problem::input(destination, "binding destination changed"));
        }
        Ok(())
    })?
    .keep();
    dirs.keep();
    Ok(())
}

impl Plan {
    fn adapter(&self, identity: &str) -> String {
        // Keep every generated identifier visible at a foreign call site in
        // one private namespace, including main's parameters and locals.
        const PREFIX: &str = "panda_bridge_";
        let mut prefix = PREFIX.to_owned();
        let mut next = 1;
        while self
            .operations
            .iter()
            .any(|op| op.symbol.starts_with(&prefix))
        {
            prefix = format!("{PREFIX}{next}_");
            next += 1;
        }
        // Only rewrite the static template. User symbols and protocol strings
        // must keep their exact spelling, even when they contain PREFIX.
        let mut code = include_str!("../../../sdk/bridge/values.c").replace(PREFIX, &prefix);
        let mut dispatch = String::new();
        for op in &self.operations {
            let mut types = vec![];
            let mut args = Vec::new();
            writeln!(
                dispatch,
                "    if (!strcmp({prefix}argv[3], \"{}\")) {{",
                op.name
            )
            .unwrap();
            for (i, p) in op.parameters.iter().enumerate() {
                writeln!(
                    dispatch,
                    "        if (!{prefix}read({i}, {})) return 2;",
                    usize::from(p.ty == Lane::Int)
                )
                .unwrap();
                if p.ty == Lane::Int {
                    types.push("int64_t");
                    args.push(format!("{prefix}args[{i}].number"));
                } else {
                    types.extend(["const uint8_t *", "size_t"]);
                    args.extend([
                        format!("{prefix}args[{i}].data"),
                        format!("{prefix}args[{i}].length"),
                    ]);
                }
            }
            dispatch.push_str("        if (fgetc(stdin) != EOF || ferror(stdin)) return 2;\n");
            if op.mode == Mode::Status {
                match op.returns {
                    Lane::Int => {
                        types.push("int64_t *");
                        args.push(format!("&{prefix}number"));
                        writeln!(dispatch, "        int64_t {prefix}number = 0;").unwrap();
                    }
                    Lane::String => {
                        types.extend(["uint8_t *", "size_t", "size_t *"]);
                        args.extend([
                            format!("{prefix}output"),
                            format!("{prefix}limit"),
                            format!("&{prefix}length"),
                        ]);
                        writeln!(dispatch, "        size_t {prefix}length = SIZE_MAX;").unwrap();
                    }
                    Lane::Unit => {}
                }
            }
            if types.is_empty() {
                types.push("void");
            }
            let ret = if op.mode == Mode::Direct {
                "int64_t"
            } else {
                "int"
            };
            writeln!(code, "extern {ret} {}({});", op.symbol, types.join(", ")).unwrap();
            let call = format!("{}({})", op.symbol, args.join(", "));
            if op.mode == Mode::Direct {
                writeln!(dispatch, "        int64_t {prefix}number = {call};").unwrap();
            } else {
                writeln!(dispatch, "        if ({call} != 0) return 3;").unwrap();
            }
            writeln!(
                dispatch,
                "        if (fputs(\"PANDA1 {identity} {}\\n\", stdout) == EOF) return 4;",
                op.name
            )
            .unwrap();
            match op.returns {
                Lane::Int => writeln!(
                    dispatch,
                    "        if (printf(\"%\" PRId64, {prefix}number) < 0) return 4;"
                )
                .unwrap(),
                Lane::String => {
                    writeln!(
                        dispatch,
                        "        if ({prefix}length > {prefix}limit) return 4;"
                    )
                    .unwrap();
                    writeln!(dispatch, "        if (fwrite({prefix}output, 1, {prefix}length, stdout) != {prefix}length) return 4;").unwrap();
                }
                Lane::Unit => {}
            }
            dispatch.push_str("        return fflush(stdout) == 0 ? 0 : 4;\n    }\n");
        }
        writeln!(code,r#"
int main(int {prefix}argc, char **{prefix}argv) {{
    if ({prefix}argc != 4 || strcmp({prefix}argv[1], "--panda-call") ||
        strcmp({prefix}argv[2], "{identity}")) return 2;
#ifdef _WIN32
    if (_setmode(_fileno(stdin), _O_BINARY) < 0 || _setmode(_fileno(stdout), _O_BINARY) < 0) return 2;
#endif
    (void){prefix}read;
    (void){prefix}output;
{dispatch}    return 2;
}}"#).unwrap();
        code
    }
}
