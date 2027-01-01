//! Lower checked IR to a standalone Rust translation unit. Source identifiers
//! and text never enter the generated program. The host rustc supplies LLVM
//! code generation, linking and the native standard library.

use crate::{
    ast::Op,
    ir::{self, Block, Collection, Expr, Host, Kind, Loop, Place, Target, Ty, Type},
    records::BOUNDS_TAG,
};
use std::fmt::Write;

mod codec;

/// Translate a checked single-file program for compilation by rustc.
pub fn emit(module: &ir::Module) -> Result<String, crate::Diagnostic> {
    translation(module, Some(module.require_entry()?))
}

pub(crate) fn translation(
    module: &ir::Module,
    entry: Option<usize>,
) -> Result<String, crate::Diagnostic> {
    crate::stack::run(module.deep, || translate(module, entry))
}

fn translate(module: &ir::Module, entry: Option<usize>) -> Result<String, crate::Diagnostic> {
    crate::pil::verify(module, "native")?;
    if !cfg!(any(target_os = "macos", target_os = "linux"))
        && let Some((_, at)) = module.native_calls.values().next()
    {
        return Err(at.issue(
            crate::Code::BACKEND,
            "the native zlib adapter supports macOS and Linux",
        ));
    }
    let mut out = include_str!("native/runtime.rs").to_owned();
    writeln!(
        out,
        "const KEY_STAGES: &[(u32, u64)] = &{:?};",
        ir::KEY_STAGES
    )
    .unwrap();
    out.push_str(include_str!("input.rs"));
    writeln!(
        out,
        "\nmod transport {{\n{}\n}}",
        include_str!("transport.rs")
    )
    .unwrap();
    out.push_str(include_str!("native/grants.rs"));
    writeln!(out, "\nmod numbers {{\n{}\n}}", include_str!("numbers.rs")).unwrap();
    writeln!(out, "\nmod decimal {{\n{}\n}}", include_str!("decimal.rs")).unwrap();
    if module.hosts.iter().any(|h| matches!(h, Host::Standard(_))) {
        writeln!(
            out,
            "\nmod standard {{\n{}\n}}",
            include_str!("standard.rs")
        )
        .unwrap();
    }
    let codecs = codec::Plan::for_module(module);
    if module.hosts.contains(&Host::Json)
        || module
            .entry_errors
            .keys()
            .any(|tag| matches!(*tag, crate::json::DECODE | crate::json::ENCODE))
    {
        writeln!(out, "\nmod json {{\n{}", include_str!("json.rs")).unwrap();
        codecs.definitions(module, &mut out);
        out.push_str("}\n");
        out.push_str(
            r#"
            thread_local!{static CODEC:RefCell<json::State>=RefCell::new(json::State::default());}
            fn error_class(tag:i32)->i32 { json::class(tag) }
            fn describe(tag:i32,name:&str)->String { CODEC.with(|s|s.borrow().describe(tag,name)) }
        "#,
        );
    } else {
        out.push_str(
            "fn error_class(tag:i32)->i32{tag} fn describe(_:i32,name:&str)->&str{name}\n",
        );
    }
    if module.unicode {
        let spaces = crate::unicode::spaces();
        writeln!(
            out,
            "const SPACE_INDICES:&[u8]=&{:?};const SPACE_MASKS:&[u32]=&{:?};",
            spaces.indices, spaces.masks
        )
        .unwrap();
        out.push_str(include_str!("native/words.rs"));
        if module.graphemes {
            let table = crate::unicode::tables();
            writeln!(
                out,
                "const RANGES:&[u32]=&{:?};const EDGES:&[u8]=&{:?};const CLASSES:usize={};",
                table.ranges, table.edges, table.classes
            )
            .unwrap();
            out.push_str(include_str!("native/segments.rs"));
        } else {
            out.push_str("fn segments(s:&str,_:bool)->impl Iterator<Item=&str>{s.char_indices().map(move |(i,c)|&s[i..i+c.len_utf8()])}\n");
        }
    }
    writeln!(out, "\nconst BOUNDS:i32={BOUNDS_TAG};").unwrap();
    for (id, r) in module.records.iter().enumerate() {
        write!(out, "#[derive(Clone)] struct R{id}(").unwrap();
        for (i, f) in r.fields.iter().enumerate() {
            let field = rust_type(module, f.ty);
            if r.tagged && i + 1 < r.fields.len() {
                write!(out, "Option<{field}>,").unwrap();
            } else {
                write!(out, "{field},").unwrap();
            }
        }
        writeln!(out, ");").unwrap();
    }
    for (id, function) in module.functions.iter().enumerate() {
        if let Some(&(binding, span)) = module.native_calls.get(&id) {
            let errors = module
                .enums
                .iter()
                .find(|e| e.name == "zlib.CompressionError")
                .filter(|e| e.variants.len() == 5)
                .ok_or_else(|| span.issue(crate::Code::BACKEND, "missing zlib failure mapping"))?;
            let operation = binding.name();
            writeln!(
                out,
                "fn f{id}(data:&ByteWindow, option:i64)->Result<Bytes,i32>{{"
            )
            .unwrap();
            writeln!(out, "data.with_bytes(|s|panda_zlib::{operation}(s,option))").unwrap();
            out.push_str(
                ".map(|bytes|Bytes(Rc::new(RefCell::new(bytes)))).map_err(|err|match err{\n",
            );
            for ((_, tag), name) in errors.variants.iter().zip(crate::ir::ZLIB_ERRORS) {
                writeln!(out, "panda_zlib::Error::{name}=>{tag},").unwrap();
            }
            out.push_str("})}\n");
        } else {
            Body::new(module, function).function(id, &codecs, &mut out);
        }
    }
    let Some(entry) = entry else { return Ok(out) };
    if module.functions[entry].fails {
        writeln!(
            out,
            "fn main()->std::process::ExitCode {{ configure(); match f{entry}() {{"
        )
        .unwrap();
        writeln!(
            out,
            "Ok(())=>std::process::ExitCode::SUCCESS, Err(tag)=>{{ let name=match error_class(tag) {{"
        )
        .unwrap();
        for (tag, name) in &module.entry_errors {
            writeln!(out, "{tag}=>{name:?},").unwrap();
        }
        out.push_str(
            r#"_=>unreachable!() };
            eprintln!("main failed: {}",describe(tag,name));
            std::process::ExitCode::FAILURE
        } } }"#,
        );
    } else {
        writeln!(out, "fn main() {{ configure(); f{entry}() }}").unwrap();
    }
    Ok(out)
}

fn literal(kind: &Kind) -> String {
    match kind {
        Kind::Int(n) => format!("({n}i64)"),
        Kind::Decimal(bits) => format!("decimal::Decimal({bits}u128)"),
        Kind::Float(bits) => format!("f64::from_bits({bits}u64)"),
        Kind::Text(text) => format!("Text::Literal({text:?})"),
        Kind::Bool(b) => b.to_string(),
        Kind::Unit => "()".into(),
        Kind::Array(values) => format!("Data::from(vec!{values:?})"),
        _ => unreachable!("checked literal"),
    }
}

fn rust_type(module: &ir::Module, ty: Type) -> String {
    match ty {
        Type::Int | Type::Domain { text: false, .. } => "i64".into(),
        Type::Float => "f64".into(),
        Type::Decimal => "decimal::Decimal".into(),
        Type::Domain { text: true, .. } | Type::Text | Type::Scalars | Type::Graphemes => {
            "Text".into()
        }
        Type::Bool => "bool".into(),
        Type::Unit => "()".into(),
        Type::ArrayText => "Data<Text>".into(),
        Type::Array(id) | Type::OwnedArray(id) | Type::BufferRows(id) => {
            format!("Data<{}>", rust_type(module, module.elements[id]))
        }
        Type::ViewRows(id) => format!("Window<{}>", rust_type(module, module.elements[id])),
        Type::ArrayInt | Type::BufferInt => "Data".into(),
        Type::ViewInt => "Window".into(),
        Type::ViewByte => "ByteWindow".into(),
        Type::BufferByte => "Bytes".into(),
        Type::Parameter(_) | Type::Enum(_) | Type::Errors(_) => "i32".into(),
        Type::Record(i) | Type::Choice(i) => format!("R{i}"),
        Type::Outcome(i) => format!(
            "Result<{},i32>",
            rust_type(module, module.outcomes[i].success)
        ),
    }
}

struct Body<'a> {
    module: &'a ir::Module,
    f: &'a ir::Function,
    loops: Vec<usize>,
    next: usize,
}

impl<'a> Body<'a> {
    fn new(module: &'a ir::Module, f: &'a ir::Function) -> Self {
        Self {
            module,
            f,
            loops: vec![],
            next: 0,
        }
    }

    fn function(&mut self, id: usize, codecs: &codec::Plan, out: &mut String) {
        let f = self.f;
        let result = rust_type(self.module, f.result);
        let value = {
            let args = (0..f.params.len())
                .map(|i| {
                    let ty = rust_type(self.module, f.locals[i]);
                    if f.direct_params.contains(&i) {
                        format!("v{i}:&mut {ty}")
                    } else if f.shared_params.contains(&i) || f.locals[i].view() {
                        format!("v{i}:&{ty}")
                    } else {
                        format!("mut v{i}:{ty}")
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            let mut types = vec![result.clone()];
            let mut output = vec!["value".to_string()];
            for &slot in &f.mutable_params {
                if f.direct_params.contains(&slot) {
                    continue;
                }
                types.push(rust_type(self.module, f.locals[slot]));
                output.push(format!("v{slot}"));
            }
            let mut ret = types.join(",");
            let mut value = output.join(",");
            if output.len() > 1 {
                ret = format!("({ret})");
                value = format!("({value})");
            }
            if f.fails {
                ret = format!("Result<{ret},i32>");
                value = format!("Ok({value})");
            }
            writeln!(out, "fn f{id}({args})->{ret} {{").unwrap();
            value
        };
        codecs.entry(id, f, out);
        for (slot, &ty) in f.locals.iter().enumerate().skip(f.params.len()) {
            writeln!(out, "let mut v{slot}:{};", rust_type(self.module, ty)).unwrap();
        }
        let body = self.block(&f.body);
        writeln!(out, "let value:{result} = {body};\n{value}").unwrap();
        writeln!(out, "}}").unwrap();
    }

    fn block(&mut self, block: &Block) -> String {
        let expressions = block.iter().map(|e| self.expr(e)).collect::<Vec<_>>();
        format!("{{\n{}\n}}", expressions.join(";\n"))
    }

    // The common IR identifies a field by its scalar range. Reconstruct a
    // type-correct tuple projection, including zero-width fields.
    fn path(&self, root: Type, offset: usize, target: Type, owned: bool) -> Option<String> {
        if root == target && offset == 0 {
            return Some(String::new());
        }
        let (Type::Record(id) | Type::Choice(id)) = root else {
            return None;
        };
        for (i, field) in self.module.records[id].fields.iter().enumerate() {
            if let Some(relative) = offset.checked_sub(field.offset)
                && relative <= self.module.scalars(&field.ty).len()
                && let Some(tail) = self.path(field.ty, relative, target, owned)
            {
                let record = &self.module.records[id];
                let unwrap = if record.tagged && i + 1 < record.fields.len() {
                    if owned {
                        ".unwrap()"
                    } else {
                        ".as_ref().unwrap()"
                    }
                } else {
                    ""
                };
                return Some(format!(".{i}{unwrap}{tail}"));
            }
        }
        None
    }

    fn place(&self, p: Place) -> String {
        self.projection(p, false)
    }

    fn projection(&self, p: Place, owned: bool) -> String {
        let suffix = self
            .path(self.f.locals[p.slot], p.offset, p.ty, owned)
            .expect("checked place");
        if self.f.direct_params.contains(&p.slot)
            || self.f.shared_params.contains(&p.slot)
            || (p.slot < self.f.params.len() && self.f.locals[p.slot].view())
        {
            format!("(*v{}){suffix}", p.slot)
        } else {
            format!("v{}{suffix}", p.slot)
        }
    }

    fn json(&mut self, op: crate::json::Op, args: &[Expr]) -> String {
        use crate::json::Lane::*;
        let mut code = "{".to_owned();
        let (mut lo, mut hi) = ("0".to_owned(), "0".to_owned());
        let mut strings = vec![];
        for (i, (arg, lane)) in args.iter().zip(op.inputs()).enumerate() {
            write!(code, "let j{i}={};", self.expr(arg)).unwrap();
            match lane {
                Text => strings.push(format!("j{i}.as_str()")),
                IntArray => {
                    lo = format!("j{i}.0.borrow().len() as i64");
                    write!(code, "CODEC.with(|s|{{let mut s=s.borrow_mut(); for &n in j{i}.0.borrow().iter(){{s.push_element(n,None);}}}});").unwrap();
                }
                TextArray => {
                    lo = format!("j{i}.0.borrow().len() as i64");
                    let raw = i64::from(matches!(
                        op,
                        crate::json::Op::EncodeItems | crate::json::Op::EncodeEntries
                    ));
                    write!(code, "CODEC.with(|s|{{let mut s=s.borrow_mut(); for text in j{i}.0.borrow().iter(){{s.push_element({raw},Some(text.as_str()));}}}});").unwrap();
                }
                Int => lo = format!("j{i}"),
                Index => hi = format!("j{i}"),
                Float => lo = format!("j{i}.to_bits() as i64"),
                Decimal => {
                    lo = format!("j{i}.0 as i64");
                    hi = format!("(j{i}.0>>64) as i64");
                }
                Bool | EncodeError | DecodeError => lo = format!("j{i} as i64"),
                Unit => unreachable!(),
            }
        }
        strings.resize(2, "\"\"".to_owned());
        if op.preserves_input() {
            lo = "json::KEEP_INPUT".to_owned();
        }
        write!(
            code,
            "let reply=CODEC.with(|s|s.borrow_mut().invoke(json::Op::{op:?},{lo},{hi},{},{}));",
            strings[0], strings[1]
        )
        .unwrap();
        let value = match op.output() {
            Text if op.preserves_input() => "j0",
            Text => "Text::Owned(Rc::new(reply.text.unwrap()))",
            IntArray => {
                "CODEC.with(|s|{let mut s=s.borrow_mut();Data::from((0..reply.lo).map(|_|s.next_element().unwrap().lo).collect())})"
            }
            TextArray => {
                "CODEC.with(|s|{let mut s=s.borrow_mut();Data::from((0..reply.lo).map(|_|Text::Owned(Rc::new(s.next_element().unwrap().text.unwrap()))).collect::<Vec<_>>())})"
            }
            Int | Index => "reply.lo",
            Float => "f64::from_bits(reply.lo as u64)",
            Decimal => "decimal::Decimal((reply.lo as u64 as u128)|((reply.hi as u128)<<64))",
            Bool => "reply.lo!=0",
            DecodeError | EncodeError => "reply.lo as i32",
            Unit => "()",
        };
        if op.failure().is_some() {
            write!(
                code,
                "if reply.status!=0{{Err(reply.status)}}else{{Ok({value})}}"
            )
            .unwrap();
        } else {
            code.push_str(value);
        }
        code.push('}');
        code
    }

    // A view is immutable and cannot escape the call. Its owner stays
    // live through the last argument and the body of the callee.
    fn argument(&mut self, target: Target, arg: &Expr) -> String {
        if matches!(target, Target::Function(_)) && matches!(arg.ty, Ty::Value(t) if t.view()) {
            if let Kind::Get(p) = arg.kind {
                return format!("&{}", self.place(p));
            }
            return format!("&({})", self.expr(arg));
        }
        self.expr(arg)
    }

    fn call(&mut self, ty: Ty, target: Target, args: &[Expr], writes: &[Place]) -> String {
        if let Target::Collection(op) = target {
            return self.collection(ty, op, args, writes);
        }
        if let Target::Host(Host::Standard(op)) = target {
            return self.standard(op, args);
        }
        if let Target::Json(op) = target {
            return self.json(op, args);
        }
        if let Target::Retype = target {
            return self.expr(&args[0]);
        }
        if let Target::Proven { op, .. } = target {
            let method = match op {
                Op::Add => "wrapping_add",
                Op::Sub => "wrapping_sub",
                Op::Mul => "wrapping_mul",
                _ => unreachable!(),
            };
            let a = self.expr(&args[0]);
            let b = self.expr(&args[1]);
            return format!("({a}).{method}({b})");
        }
        if let Target::Require = target {
            let receiver = self.expr(&args[0]);
            let error = self.expr(&args[1]);
            return format!("({receiver}).0.ok_or({error})");
        }
        if let Target::Variant { layout, start, tag } = target {
            let mut out = format!("R{layout}(");
            for i in 0..self.module.records[layout].fields.len() - 1 {
                if let Some(e) = i.checked_sub(start).and_then(|j| args.get(j)) {
                    write!(out, "Some({}),", self.expr(e)).unwrap();
                } else {
                    out.push_str("None,");
                }
            }
            write!(out, "{tag}i32)").unwrap();
            return out;
        }
        if let Target::Numeric(ir::Numeric::DecimalArithmetic { operation, scale }) = target {
            let a = self.expr(&args[0]);
            let b = self.expr(&args[1]);
            return format!("({a}).arithmetic({b},{operation},{scale})");
        }
        if let Target::Numeric(ir::Numeric::DecimalCompare(op)) = target {
            let a = self.expr(&args[0]);
            let b = self.expr(&args[1]);
            let pred = match op {
                Op::Less => "is_lt",
                Op::LessEqual => "is_le",
                Op::Equal => "is_eq",
                Op::Greater => "is_gt",
                Op::GreaterEqual => "is_ge",
                _ => unreachable!(),
            };
            return format!("({a}).compare({b}).{pred}()");
        }
        if target == Target::Host(Host::CreateFile) {
            let path = self.expr(&args[0]);
            let data = self.expr(&args[1]);
            return format!(
                "{{let path={path};({data}).with_bytes(|s|grants().create_file(path.as_str(),s)).ok_or({}i32)}}",
                crate::records::FILE_TAG
            );
        }
        if let Target::TextCompare { exact } = target {
            let left = self.expr(&args[0]);
            let right = self.expr(&args[1]);
            return if exact {
                format!("(({left}).as_str()==({right}).as_str())")
            } else {
                format!("({left}).as_str().contains(({right}).as_str())")
            };
        }
        let mut evaluate = String::new();
        let transfer = matches!(target, Target::Function(i)
            if self.module.functions[i].mutable_params.iter().any(|&index| matches!(args[index].kind, Kind::Move(_))));
        let args = if let Target::Function(i) = target
            && !self.module.functions[i].direct_params.is_empty()
        {
            // Evaluate ordinary arguments in source order before taking
            // references. A later value can read an earlier mutable input.
            let callee = &self.module.functions[i];
            args.iter()
                .enumerate()
                .map(|(index, a)| {
                    if callee.direct_params.contains(&index) {
                        let Kind::Get(p) = a.kind else {
                            unreachable!("verified mutable value")
                        };
                        format!("&mut {}", self.place(p))
                    } else {
                        write!(evaluate, "let a{index}={};", self.argument(target, a)).unwrap();
                        format!("a{index}")
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        } else {
            args.iter()
                .enumerate()
                .map(|(index, a)| {
                    if let Target::Function(i) = target {
                        let callee = &self.module.functions[i];
                        if let Some(p) = callee.shared_place(args, index) {
                            return format!("&{}", self.place(p));
                        }
                        if callee.shared_params.contains(&index) {
                            return format!("&({})", self.expr(a));
                        }
                    }
                    self.argument(target, a)
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let index = match target {
            Target::Assert => return format!("assert!({args})"),
            Target::Numeric(op) => {
                use ir::Numeric::*;
                return match op {
                    IntToDecimal => format!("decimal::Decimal::from_int({args})"),
                    FloatToDecimal { round } => {
                        format!("decimal::Decimal::from_float({args},{round})")
                    }
                    DecimalToInt { round } => format!("({args}).to_int({round})"),
                    DecimalToFloat { round: false } => format!("({args}).to_float(false)"),
                    DecimalToFloat { round: true } => format!("({args}).to_float(true).unwrap()"),
                    DecimalArithmetic { .. } | DecimalCompare(_) => unreachable!(),
                    IntToFloat { round: true } => format!("(({args}) as f64)"),
                    IntToFloat { round: false } => format!("numbers::exact_float({args})"),
                    FloatToInt { round } => format!("float_to_int({args},{round})"),
                };
            }
            Target::Host(Host::PrintDecimal) => return format!("println!(\"{{}}\", {args})"),
            Target::Host(Host::PrintInt) => return format!("print({args})"),
            Target::Host(Host::PrintFloat) => {
                return format!("println!(\"{{}}\", numbers::float_text({args}))");
            }
            Target::Host(Host::ReadLine) => {
                let Ty::Value(Type::Outcome(outcome)) = ty else {
                    unreachable!()
                };
                let Type::Choice(id) = self.module.outcomes[outcome].success else {
                    unreachable!()
                };
                return format!(
                    "read_line(&mut std::io::stdin().lock()).map(|line|{{let tag=i32::from(line.is_none()); R{id}(line.map(|s|Text::Owned(Rc::new(s))),tag)}}).map_err(|_|{}i32)",
                    crate::records::INPUT_TAG
                );
            }
            Target::Host(Host::ReadStdin) => {
                return format!(
                    "read_text(std::io::stdin().lock()).map(|s|Text::Owned(Rc::new(s))).ok_or({}i32)",
                    crate::records::INPUT_TAG
                );
            }
            Target::Host(Host::ReadFileBytes) => {
                return format!(
                    "grants().read_file_bytes(({args}).as_str()).map(|bytes|Bytes(Rc::new(RefCell::new(bytes)))).ok_or({}i32)",
                    crate::records::FILE_TAG
                );
            }
            Target::Host(host @ (Host::ReadFile | Host::NetworkRequest)) => {
                let (method, tag) = if host == Host::ReadFile {
                    ("read_file", crate::records::FILE_TAG)
                } else {
                    ("network", crate::records::NETWORK_TAG)
                };
                return format!(
                    "grants().{method}(({args}).as_str()).map(|s|Text::Owned(Rc::new(s))).ok_or({tag}i32)"
                );
            }
            Target::Host(Host::PrintText) => {
                return format!("println!(\"{{}}\",({args}).as_str())");
            }
            Target::Host(_) => {
                unreachable!("pure numeric services are lowered from numeric operations")
            }
            Target::Constructor => {
                let Ty::Value(Type::Record(id)) = ty else {
                    unreachable!()
                };
                return format!("R{id}({args})");
            }
            Target::Success => return format!("Ok::<_,i32>({args})"),
            Target::Failure(t) => {
                return format!("Err::<{},i32>({args})", rust_type(self.module, t));
            }
            Target::Retype | Target::Proven { .. } | Target::Require | Target::Variant { .. } => {
                unreachable!()
            }
            Target::Function(i) => i,
            Target::Json(_) | Target::Collection(_) | Target::TextCompare { .. } => unreachable!(),
        };
        let callee = &self.module.functions[index];
        let mut call = format!("f{index}({args})");
        if !evaluate.is_empty() {
            call = format!("{{{evaluate}{call}}}");
        }
        if writes.len() == callee.direct_params.len() {
            return call;
        }
        let mut outputs = String::from("answer");
        let mut commits = String::new();
        for (i, &place) in writes.iter().enumerate() {
            if callee.direct_params.contains(&callee.mutable_params[i]) {
                continue;
            }
            write!(outputs, ",change{i}").unwrap();
            write!(commits, "{}=change{i};", self.place(place)).unwrap();
        }
        if transfer {
            // PIL permits a moved mutable operand only beneath try. Exit
            // before the local could be used without its replacement.
            format!("{{let ({outputs})={call}?; {commits} Ok::<_,i32>(answer)}}")
        } else if self.module.functions[index].fails {
            format!(
                "match {call} {{ Ok(({outputs}))=>{{{commits} Ok(answer)}},Err(err)=>Err(err) }}"
            )
        } else {
            format!("{{let ({outputs})={call}; {commits} answer}}")
        }
    }

    fn collection(&mut self, ty: Ty, op: Collection, args: &[Expr], writes: &[Place]) -> String {
        if op == Collection::Length
            && let Some(text) = args[0].word_source()
        {
            return format!(
                "(word_spans(({}).as_str()).count() as i64)",
                self.expr(text)
            );
        }
        let values = args.iter().map(|a| self.expr(a)).collect::<Vec<_>>();
        if let Collection::Elements(element) = op {
            return format!(
                "Data::<{}>::from(vec![{}])",
                rust_type(self.module, element),
                values.join(",")
            );
        }
        let data = &values[0];
        let window = || match args[0].kind {
            Kind::Get(p) if p.ty.view() => self.place(p),
            _ => format!("({data}).view()"),
        };
        let direct = match args[0].kind {
            Kind::Borrow(p)
                if !p.ty.byte_storage() && p.ty.row_element(&self.module.elements).is_some() =>
            {
                Some(self.place(p))
            }
            _ => None,
        };
        match op {
            Collection::Elements(_) => unreachable!(),
            Collection::KeyHash | Collection::KeyEqual => {
                let text = matches!(
                    args[0].ty,
                    Ty::Value(Type::Text | Type::Domain { text: true, .. })
                );
                if op == Collection::KeyEqual {
                    if text {
                        format!("(({data}).as_str()==({}).as_str())", values[1])
                    } else {
                        format!("(({data})==({}))", values[1])
                    }
                } else if text {
                    format!("hash_text(({data}).as_str())")
                } else {
                    format!("hash_int(({data}) as i64)")
                }
            }
            Collection::PopOwned => {
                let Ty::Value(Type::Choice(layout)) = ty else {
                    unreachable!()
                };
                let place = self.place(writes[0]);
                format!(
                    "{{let item={place}.pop_owned();let tag=i32::from(item.is_none());R{layout}(item,tag)}}"
                )
            }
            Collection::TrimLast => {
                let place = self.place(writes[0]);
                let exclusive = writes[0].ty.exclusive();
                format!(
                    "{{let count={};{place}.trim_last(count,{exclusive})}}",
                    values[1]
                )
            }
            Collection::Append => {
                let place = self.place(writes[0]);
                format!(
                    "{{let value={};let reserve={};{place}.append(value,reserve,{})}}",
                    values[1],
                    values[2],
                    writes[0].ty.exclusive()
                )
            }
            Collection::Allocate {
                ty: storage,
                checked,
            } => {
                let init = values.get(1).map(String::as_str).unwrap_or("()");
                let operation = match storage {
                    Type::BufferByte => "Bytes::new(count,init)".into(),
                    t if values.len() == 1 => {
                        let item = t.array_element(&self.module.elements).unwrap();
                        format!(
                            "Data::from(Vec::<{}>::with_capacity(count as usize))",
                            rust_type(self.module, item)
                        )
                    }
                    _ => "Data::new(count,init)".into(),
                };
                let result = if checked {
                    let byte = if storage == Type::BufferByte {
                        " || !(0..=255).contains(&init)"
                    } else {
                        ""
                    };
                    format!(
                        "if !(0..={}i64).contains(&count){byte} {{Err(BOUNDS)}} else {{Ok({operation})}}",
                        ir::MAX_LENGTH
                    )
                } else {
                    operation
                };
                format!("{{let count={data};let init={init};{result}}}")
            }
            Collection::Freeze => data.clone(),
            Collection::Thaw => format!("({data}).unique()"),
            Collection::Length => match direct {
                Some(place) => format!("{place}.length()"),
                None => format!("({}.count as i64)", window()),
            },
            Collection::Read => {
                let Ty::Value(Type::Choice(id)) = ty else {
                    unreachable!()
                };
                format!(
                    "{{let item={}.read({});let tag=i32::from(item.is_none());R{id}(item,tag)}}",
                    direct.unwrap_or_else(window),
                    values[1]
                )
            }
            Collection::View if matches!(ty, Ty::Value(Type::Scalars | Type::Graphemes)) => {
                data.clone()
            }
            Collection::Count => format!(
                "(segments(({data}).as_str(),{}).count() as i64)",
                args[0].ty == Ty::Value(Type::Graphemes)
            ),
            Collection::Words => format!("words(({data}).as_str())"),
            Collection::View => format!("({data}).view()"),
            Collection::Slice => format!("({data}).view().slice({},{})", values[1], values[2]),
            Collection::Fill | Collection::Write => {
                let place = self.place(writes[0]);
                let exclusive = writes[0].ty.exclusive();
                // Evaluate all index/value expressions before the write.
                if op == Collection::Fill {
                    format!(
                        "{{let input={};{place}.fill(input,{exclusive})}}",
                        values[1]
                    )
                } else {
                    format!(
                        "{{let index={};let input={};{place}.write(index,input,{exclusive})}}",
                        values[1], values[2]
                    )
                }
            }
        }
    }

    fn repeat(&mut self, control: &Loop, body: &Block, otherwise: &Block) -> String {
        let id = self.next;
        self.next += 1;
        // The natural exit belongs to the enclosing loop's lexical scope.
        let normal = self.block(otherwise);
        self.loops.push(id);
        let body = self.block(body);
        self.loops.pop();
        match control {
            Loop::Forever => format!("'l{id}: loop {{ {body}; }}"),
            Loop::While(condition) => {
                let condition = self.expr(condition);
                format!("'l{id}: loop {{ if !({condition}) {{break 'l{id} {normal};}} {body}; }}")
            }
            Loop::For(slot, values) => {
                let scan = match values.ty {
                    Ty::Value(Type::Scalars | Type::Graphemes) => {
                        let groups = values.ty == Ty::Value(Type::Graphemes);
                        Some((values.as_ref(), format!("segments(text.as_str(),{groups})")))
                    }
                    _ => values
                        .word_source()
                        .map(|s| (s, "word_spans(text.as_str())".to_owned())),
                };
                if let Some((source, iterator)) = scan {
                    let source = self.expr(source);
                    return format!(
                        "{{let text={source};let mut cursor={iterator};'l{id}: loop {{let Some(next)=cursor.next() else {{break 'l{id} {normal};}};v{slot}=copy_text(next);{body};}}}}"
                    );
                }
                let values = self.expr(values);
                format!(
                    "{{let seq=({values}).view(); let mut cursor=0usize;
'l{id}: loop {{
if cursor>=seq.count {{break 'l{id} {normal};}}
v{slot}=seq.read(cursor as i64).unwrap(); cursor+=1;
{body};
}} }}"
                )
            }
        }
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr) -> String {
        let float = left.ty == Ty::Value(Type::Float);
        let left = self.expr(left);
        let right = self.expr(right);
        if float {
            let symbol = match op {
                Op::Add => "+",
                Op::Sub => "-",
                Op::Div => "/",
                Op::Mul => "*",
                Op::Equal => "==",
                Op::Less => "<",
                Op::Greater => ">",
                Op::LessEqual => "<=",
                Op::GreaterEqual => ">=",
                _ => unreachable!(),
            };
            return format!("(({left}){symbol}({right}))");
        }
        let method = match op {
            Op::Add => "checked_add",
            Op::Sub => "checked_sub",
            Op::Mul => "checked_mul",
            Op::Div | Op::Floor => {
                return format!("numbers::quotient({left}, {right}, {})", op == Op::Floor);
            }
            Op::Mod => return format!("numbers::remainder({left}, {right})"),
            Op::Less => return format!("(({left})<({right}))"),
            Op::Greater => return format!("(({left})>({right}))"),
            Op::LessEqual => return format!("(({left})<=({right}))"),
            Op::GreaterEqual => return format!("(({left})>=({right}))"),
            Op::Equal => return format!("(({left})==({right}))"),
        };
        format!("({left}).{method}({right}).ok_or(1i32)")
    }

    fn expr(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            Kind::Int(_)
            | Kind::Float(_)
            | Kind::Decimal(_)
            | Kind::Bool(_)
            | Kind::Text(_)
            | Kind::Array(_)
            | Kind::Unit => literal(&expr.kind),
            Kind::Tag(tag) => format!("{tag}i32"),
            Kind::Get(p) | Kind::Borrow(p) => format!("{}.clone()", self.place(*p)),
            Kind::Move(p) => self.projection(*p, true),
            Kind::Field(source, offset) => {
                let (Ty::Value(root), Ty::Value(field)) = (source.ty, expr.ty) else {
                    unreachable!()
                };
                let path = self
                    .path(root, *offset, field, true)
                    .expect("checked field");
                format!("({}){path}", self.expr(source))
            }
            Kind::Set(place, rhs) => format!("{}={}", self.place(*place), self.expr(rhs)),
            Kind::Binary(op, left, right) => self.binary(*op, left, right),
            Kind::Call {
                target,
                args,
                writes,
            } => self.call(expr.ty, *target, args, writes),
            Kind::Sequence(body) => self.block(body),
            Kind::Discard(inner) => format!("{{ let _ = {}; }}", self.expr(inner)),
            Kind::Try(inner) => format!("({})?", self.expr(inner)),
            Kind::Fail(error) => format!("return Err({})", self.expr(error)),
            Kind::If {
                condition,
                then,
                otherwise,
            } => format!(
                "if ({}) {} else {}",
                self.expr(condition),
                self.block(then),
                self.block(otherwise)
            ),
            Kind::Switch {
                value,
                arms,
                fallback,
            } => {
                let mut switch = format!("match error_class({}) {{", self.expr(value));
                for (tag, branch) in arms {
                    write!(switch, "{tag}=>{},", self.block(branch)).unwrap();
                }
                write!(switch, "_=>{} }}", self.block(fallback)).unwrap();
                switch
            }
            Kind::Match {
                value,
                slot,
                error_slot,
                ok,
                err,
            } => {
                let bind = |slot: &Option<usize>| {
                    slot.map(|s| format!("v{s}=payload;")).unwrap_or_default()
                };
                format!(
                    "match {} {{ Ok(payload)=>{{{} {}}},Err(payload)=>{{{} {}}} }}",
                    self.expr(value),
                    bind(slot),
                    self.block(ok),
                    bind(error_slot),
                    self.block(err)
                )
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => self.repeat(control, body, otherwise),
            Kind::Break(value) => {
                let val = value
                    .as_ref()
                    .map(|e| self.expr(e))
                    .unwrap_or_else(|| "()".into());
                format!("break 'l{} {val}", self.loops.last().unwrap())
            }
            Kind::Unreachable => "unreachable!()".into(),
            Kind::Continue => format!("continue 'l{}", self.loops.last().unwrap()),
        }
    }
}

impl Body<'_> {
    fn standard(&mut self, op: crate::standard::Op, args: &[Expr]) -> String {
        use crate::standard::Lane::*;
        let c = op.contract();
        let mut code = "{".to_string();
        let mut nums = ["0".to_owned(), "0".to_owned()];
        let mut strings = vec![];
        let mut items = "&standard::Parts::default()".to_owned();
        let mut view = None;
        for (i, (a, (lane, _))) in args.iter().zip(c.inputs).enumerate() {
            write!(code, "let s{i}={};", self.expr(a)).unwrap();
            match lane {
                Text => strings.push(format!("s{i}.as_str()")),
                Bytes => view = Some(i),
                Strings => {
                    write!(code,"let mut list=standard::Parts::default();for s in s{i}.0.borrow().iter(){{list.push(s.as_str());}}").unwrap();
                    items = "&list".to_owned();
                }
                Int => nums[i] = format!("s{i}"),
                Float => nums[i] = format!("s{i}.to_bits() as i64"),
                Decimal => {
                    nums[0] = format!("s{i}.0 as i64");
                    nums[1] = format!("(s{i}.0>>64) as i64");
                }
                Bool | Unit => unreachable!(),
            }
        }
        strings.resize(3, "\"\"".to_owned());
        let bytes = if view.is_some() { "raw" } else { "&[]" };
        let call = format!(
            "standard::invoke(standard::Op::{op:?},grants(),[{}],[{}],{items},{bytes})",
            nums.join(","),
            strings.join(",")
        );
        if let Some(i) = view {
            write!(code, "let reply=s{i}.with_bytes(|raw|{call});").unwrap();
        } else {
            write!(code, "let reply={call};").unwrap();
        }
        let value = match c.output {
            Text => "Text::Owned(Rc::new(r.text.unwrap()))",
            Strings => {
                "Data::from(r.items.into_iter().map(|s|Text::Owned(Rc::new(s))).collect::<Vec<_>>())"
            }
            Bool => "r.number!=0",
            Unit => "()",
            Int => "r.number",
            Float => "f64::from_bits(r.number as u64)",
            Decimal => "decimal::Decimal::unpack(r.number, r.high).unwrap()",
            Bytes => unreachable!(),
        };
        write!(code, "reply.map(|r|{value})").unwrap();
        if c.failure.is_none() {
            code.push_str(".unwrap()");
        }
        code.push('}');
        code
    }
}
