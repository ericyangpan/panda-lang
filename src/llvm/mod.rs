//! Direct PIL to LLVM IR lowering. Internal functions consume their arguments
//! and return flattened scalar lanes. Only primitive C ABI calls cross modules.
//! The native driver supplies the target triple and platform layout.
mod body;
mod calls;
mod collections;
mod sdk;
mod zlib;

use crate::{
    Code, Diagnostic, Span,
    ast::Op,
    diagnostic::Result,
    ir::{Block, Collection, Expr, Function, Host, Kind, Loop, Module, Place, Target, Ty, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// The compiler, not the package being compiled, selects the reviewed ABI.
pub const WINDOW_PLAN: &str = "cb3eed8ec6aef9f1ab295f08c87372e0777f23a26f8870a64f54c1f9f58fb55d";

/// Emit target-independent, textual LLVM IR for a checked executable.
pub fn emit(module: &Module) -> Result<String> {
    translate(module, false)
}

pub(crate) fn gui(module: &Module) -> Result<String> {
    translate(module, true)
}

fn translate(module: &Module, gui: bool) -> Result<String> {
    crate::stack::run(module.deep, || {
        crate::pil::verify(module, "llvm")?;
        let entry = module.require_entry()?;
        // A GUI using just the small object decoder need not link the full
        // codec. Extended JSON operations share a single path table across
        // the entire program, including callers of other functions.
        let mut compact = gui;
        loop {
            let mut program = Program {
                compact,
                extended: false,
                module,
                gui,
                pending: BTreeSet::from([entry]),
                emitted: BTreeSet::new(),
                imports: BTreeSet::new(),
                literals: BTreeMap::new(),
            };
            let mut functions = String::new();
            while let Some(id) = program.pending.pop_first() {
                if program.emitted.insert(id) {
                    Body::emit(&mut program, id, &mut functions)?;
                }
            }
            if compact && program.extended {
                compact = false;
                continue;
            }
            program.entry(entry, &mut functions);
            let mut ir = String::from("source_filename = \"panda\"\n\n");
            for (bytes, id) in program.literals {
                let n = bytes.len();
                write!(ir, "@s{id} = private constant {{ i64, i64, [{n} x i8] }} {{ i64 0, i64 {n}, [{n} x i8] c\"").unwrap();
                for byte in bytes.bytes() {
                    write!(ir, "\\{byte:02X}").unwrap();
                }
                ir.push_str("\" }, align 8\n");
            }
            for declaration in program.imports {
                writeln!(ir, "{declaration}").unwrap();
            }
            ir.push_str(&functions);
            return Ok(ir);
        }
    })
}

struct Program<'m> {
    module: &'m Module,
    gui: bool,
    compact: bool,
    extended: bool,
    pending: BTreeSet<usize>,
    emitted: BTreeSet<usize>,
    imports: BTreeSet<String>,
    literals: BTreeMap<String, usize>,
}

impl Program<'_> {
    fn literal(&mut self, text: &str) -> Value {
        let next = self.literals.len();
        let id = self.literals.entry(text.into()).or_insert(next);
        Value::new(Lane::Text, format!("@s{id}"))
    }

    fn entry(&mut self, id: usize, out: &mut String) {
        out.push_str("\ndefine i32 @main() {\n");
        if !self.gui {
            self.imports
                .insert("declare void @p_sdk_configure()".into());
            out.push_str("  call void @p_sdk_configure()\n");
        }
        if !self.module.functions[id].fails {
            writeln!(out, "  call void @f{id}()\n  ret i32 0\n}}").unwrap();
            return;
        }
        writeln!(out, "  %error = call i64 @f{id}()").unwrap();
        let mut class = "%error";
        if self
            .module
            .entry_errors
            .keys()
            .any(|tag| matches!(*tag, crate::json::DECODE | crate::json::ENCODE))
        {
            out.push_str("  %kind = icmp slt i64 %error, 0\n");
            let negative = if self.compact {
                crate::json::DECODE.to_string()
            } else {
                out.push_str("  %code = and i64 %error, 255\n");
                "%code".into()
            };
            writeln!(
                out,
                "  %class = select i1 %kind, i64 {negative}, i64 %error"
            )
            .unwrap();
            class = "%class";
        }
        writeln!(out, "  switch i64 {class}, label %bad [i64 0, label %ok").unwrap();
        for tag in self.module.entry_errors.keys() {
            writeln!(out, "    i64 {tag}, label %e{tag}").unwrap();
        }
        out.push_str("  ]\nok:\n  ret i32 0\n");
        for (&tag, name) in &self.module.entry_errors {
            let message = self.literal(name);
            let report = if matches!(tag, crate::json::DECODE | crate::json::ENCODE) {
                if self.compact {
                    "p_json_report"
                } else {
                    "p_sdk_json_report"
                }
            } else {
                "p_report"
            };
            self.imports
                .insert(format!("declare void @{report}(ptr, i64)"));
            writeln!(
                out,
                "e{tag}:\n  call void @{report}(ptr {}, i64 %error)\n  br label %bad",
                message.ir
            )
            .unwrap();
        }
        out.push_str("bad:\n  ret i32 1\n}\n");
    }
}

fn unsupported(span: Span, what: impl std::fmt::Display) -> Diagnostic {
    span.issue(
        Code::BACKEND,
        format!("LLVM backend does not support {what}"),
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lane {
    Int,
    Text,
    Rows,
}

impl Lane {
    fn ty(self) -> &'static str {
        if self == Self::Int { "i64" } else { "ptr" }
    }
    fn zero(self) -> Value {
        Value::new(self, if self == Self::Int { "0" } else { "null" })
    }
}

fn layout(module: &Module, ty: Type, at: Span) -> Result<Vec<Lane>> {
    module
        .scalars(&ty)
        .iter()
        .map(|&t| match t {
            Type::Int
            | Type::Float
            | Type::Enum(_)
            | Type::Errors(_)
            | Type::Bool
            | Type::Domain { text: false, .. } => Ok(Lane::Int),
            Type::Text
            | Type::Domain { text: true, .. }
            | Type::Scalars
            | Type::Graphemes
            | Type::BufferByte
            | Type::ViewByte => Ok(Lane::Text),
            Type::ArrayText
            | Type::ArrayInt
            | Type::Array(_)
            | Type::OwnedArray(_)
            | Type::BufferInt
            | Type::BufferRows(_)
            | Type::ViewInt
            | Type::ViewRows(_) => Ok(Lane::Rows),
            _ => Err(unsupported(at, format!("{t:?}"))),
        })
        .collect()
}

fn result_type(lanes: &[Lane]) -> String {
    match lanes {
        [] => "void".into(),
        [lane] => lane.ty().into(),
        _ => format!(
            "{{ {} }}",
            lanes.iter().map(|t| t.ty()).collect::<Vec<_>>().join(", ")
        ),
    }
}

#[derive(Clone)]
struct Value {
    lane: Lane,
    ir: String,
}
type Values = Vec<Value>;

impl Value {
    fn new(lane: Lane, ir: impl Into<String>) -> Self {
        Self {
            lane,
            ir: ir.into(),
        }
    }
    fn ptr(addr: impl Into<String>) -> Self {
        Self::new(Lane::Text, addr)
    }
    fn int(n: impl ToString) -> Self {
        Self::new(Lane::Int, n.to_string())
    }
    fn typed(&self) -> String {
        format!("{} {}", self.lane.ty(), self.ir)
    }
}

fn operands(values: &[Value]) -> String {
    values
        .iter()
        .map(Value::typed)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone)]
struct Join {
    label: String,
    slots: Values,
}
struct Repeat {
    exit: Join,
    advance: String,
    keep: usize,
}

// A direct loan can never fail after a write. Other mutable parameters
// keep a private value and only replace the caller's slots on success.
fn direct(function: &Function, slot: usize) -> bool {
    function.direct_params.contains(&slot)
        || (function.locals[slot].exclusive() && function.mutable_params.contains(&slot))
}

struct Body<'a, 'm> {
    program: &'a mut Program<'m>,
    function: &'m Function,
    locals: Vec<Values>,
    returns: Vec<Lane>,
    // Scratch slots always live in the entry block, including inside loops.
    frame: String,
    // Calls finish evaluating arguments before borrowing these two spans.
    scratch: usize,
    sdk_output: bool,
    code: String,
    next: usize,
    live: bool,
    loops: Vec<Repeat>,
    // Values still owned by an enclosing expression on an early exit.
    temps: Values,
}
