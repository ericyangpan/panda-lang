use super::*;
use crate::{json, numbers, standard};

impl Body<'_, '_> {
    pub(super) fn invoke(&mut self, name: &str, result: Option<Lane>, args: &[Value]) -> String {
        let ty = result.map_or("void", Lane::ty);
        let signature = args
            .iter()
            .map(|v| v.lane.ty())
            .collect::<Vec<_>>()
            .join(", ");
        self.program
            .imports
            .insert(format!("declare {ty} @p_{name}({signature})"));
        let call = format!("call {ty} @p_{name}({})", operands(args));
        if result.is_some() {
            self.reg(call)
        } else {
            self.line(call);
            String::new()
        }
    }

    pub(super) fn rt(&mut self, name: &str, result: Lane, args: &[Value]) -> Value {
        Value::new(result, self.invoke(name, Some(result), args))
    }

    pub(super) fn select(
        &mut self,
        bit: &str,
        yes: impl std::fmt::Display,
        no: impl std::fmt::Display,
    ) -> Value {
        Value::int(self.reg(format_args!("select i1 {bit}, i64 {yes}, i64 {no}")))
    }

    pub(super) fn class(&mut self, raw: &Value) -> Value {
        // The full codec stores the failure class in the low byte.
        let negative = self.reg(format_args!("icmp slt i64 {}, 0", raw.ir));
        let kind = if self.program.compact {
            json::DECODE.to_string()
        } else {
            self.reg(format_args!("and i64 {}, 255", raw.ir))
        };
        self.select(&negative, kind, &raw.ir)
    }

    pub(super) fn binary(&mut self, op: Op, args: &[Value]) -> Values {
        let (x, y) = (&args[0].ir, &args[1].ir);
        let predicate = match op {
            Op::Add | Op::Sub | Op::Mul => {
                let instr = arithmetic(op);
                let name = format!("llvm.s{instr}.with.overflow.i64");
                self.program
                    .imports
                    .insert(format!("declare {{ i64, i1 }} @{name}(i64, i64)"));
                let pair = self.reg(format_args!("call {{ i64, i1 }} @{name}(i64 {x}, i64 {y})"));
                let value = self.reg(format_args!("extractvalue {{ i64, i1 }} {pair}, 0"));
                let failed = self.reg(format_args!("extractvalue {{ i64, i1 }} {pair}, 1"));
                return vec![
                    Value::int(value),
                    self.select(&failed, numbers::OVERFLOW, 0),
                ];
            }
            Op::Div | Op::Floor | Op::Mod => return self.division(op, x, y),
            Op::Less => "slt",
            Op::LessEqual => "sle",
            Op::Greater => "sgt",
            Op::GreaterEqual => "sge",
            Op::Equal => "eq",
        };
        let test = self.reg(format_args!("icmp {predicate} i64 {x}, {y}"));
        vec![self.select(&test, 1, 0)]
    }

    fn division(&mut self, op: Op, x: &str, y: &str) -> Values {
        // LLVM sdiv and srem are undefined for zero and MIN / -1. Select
        // a safe divisor before either instruction, even on a failing path.
        let zero = self.reg(format_args!("icmp eq i64 {y}, 0"));
        let min = self.reg(format_args!("icmp eq i64 {x}, {}", i64::MIN));
        let neg = self.reg(format_args!("icmp eq i64 {y}, -1"));
        let overflow = self.reg(format_args!("and i1 {min}, {neg}"));
        let invalid = self.reg(format_args!("or i1 {zero}, {overflow}"));
        let safe = self.select(&invalid, 1, y).ir;
        let rem = self.reg(format_args!("srem i64 {x}, {safe}"));
        let inexact = self.reg(format_args!("icmp ne i64 {rem}, 0"));
        let sign = self.reg(format_args!("xor i64 {x}, {y}"));
        let negative = self.reg(format_args!("icmp slt i64 {sign}, 0"));
        let adjust = self.reg(format_args!("and i1 {negative}, {inexact}"));
        let (value, error) = if op == Op::Mod {
            let add = self.select(&adjust, y, 0).ir;
            (
                self.reg(format_args!("add i64 {rem}, {add}")),
                Value::int(0),
            )
        } else {
            let quotient = self.reg(format_args!("sdiv i64 {x}, {safe}"));
            let (q, status) = if op == Op::Floor {
                let sub = self.select(&adjust, 1, 0).ir;
                (
                    self.reg(format_args!("sub i64 {quotient}, {sub}")),
                    Value::int(0),
                )
            } else {
                (
                    quotient,
                    self.select(&inexact, numbers::INEXACT_DIVISION, 0),
                )
            };
            (q, self.select(&overflow, numbers::OVERFLOW, status.ir))
        };
        vec![
            Value::int(value),
            self.select(&zero, numbers::DIVISION_BY_ZERO, error.ir),
        ]
    }

    fn function(&mut self, id: usize, args: &[Value], lanes: &[Lane]) -> Values {
        self.program.pending.insert(id);
        let ty = result_type(lanes);
        let call = format!("call {ty} @f{id}({})", operands(args));
        match lanes {
            [] => {
                self.line(call);
                vec![]
            }
            [lane] => vec![Value::new(*lane, self.reg(call))],
            _ => {
                let aggregate = self.reg(call);
                lanes
                    .iter()
                    .enumerate()
                    .map(|(i, lane)| {
                        Value::new(
                            *lane,
                            self.reg(format_args!("extractvalue {ty} {aggregate}, {i}")),
                        )
                    })
                    .collect()
            }
        }
    }

    fn invoke_function(
        &mut self,
        id: usize,
        exprs: &[Expr],
        writes: &[Place],
        lanes: &[Lane],
    ) -> Result<Values> {
        let callee = &self.program.module.functions[id];
        if let Some(&(binding, span)) = self.program.module.native_calls.get(&id) {
            let args = self.arguments(exprs)?;
            let result = self.zlib(binding, &args, span)?;
            self.release(&args);
            return Ok(result);
        }
        let slots = |body: &Self, place: Place| {
            let n = body.program.module.scalars(&place.ty).len();
            body.locals[place.slot][place.offset..place.offset + n]
                .iter()
                .map(|v| Value::ptr(&v.ir))
                .collect::<Values>()
        };
        let mark = self.temps.len();
        let mut args = vec![];
        for (i, arg) in exprs.iter().enumerate() {
            if direct(callee, i) {
                let (Kind::Get(p) | Kind::Borrow(p)) = arg.kind else {
                    unreachable!("verified loan")
                };
                args.extend(slots(self, p));
            } else {
                let values = self.expr(arg)?;
                self.temps
                    .extend(values.iter().filter(|v| v.lane != Lane::Int).cloned());
                args.extend(values);
            }
        }
        self.temps.truncate(mark);
        for (&slot, &place) in callee.mutable_params.iter().zip(writes) {
            if !direct(callee, slot) {
                args.extend(slots(self, place));
            }
        }
        Ok(self.function(id, &args, lanes))
    }

    pub(super) fn call(
        &mut self,
        target: Target,
        exprs: &[Expr],
        writes: &[Place],
        lanes: &[Lane],
        at: Span,
    ) -> Result<Values> {
        if let Target::Function(id) = target {
            return self.invoke_function(id, exprs, writes, lanes);
        }
        if let Target::Collection(op) = target {
            return self.collection(op, exprs, writes, lanes, at);
        }
        if self.program.gui && target == Target::Host(Host::Standard(standard::Op::NativeText)) {
            return self.window(exprs, at);
        }
        let mut args = self.arguments(exprs)?;
        let result = match target {
            // These operations transfer ownership of their arguments.
            Target::Function(_) | Target::Collection(_) => unreachable!(),
            Target::Retype | Target::Constructor => {
                return Ok(args);
            }
            Target::Success => {
                args.push(Value::int(0));
                return Ok(args);
            }
            Target::Failure(_) => {
                let mut values: Values = lanes.iter().map(|l| l.zero()).collect();
                *values.last_mut().unwrap() = args.pop().unwrap();
                return Ok(values);
            }
            Target::Require => {
                let error = args.pop().unwrap();
                let missing = args.pop().unwrap();
                let test = self.reg(format_args!("icmp ne i64 {}, 0", missing.ir));
                args.push(self.select(&test, error.ir, 0));
                return Ok(args);
            }
            Target::Variant { layout, start, tag } => {
                let offset = self.program.module.records[layout].fields[start].offset;
                let mut values: Values = lanes.iter().map(|l| l.zero()).collect();
                values[offset..offset + args.len()].clone_from_slice(&args);
                *values.last_mut().unwrap() = Value::int(tag);
                return Ok(values);
            }
            Target::Numeric(op) => self.numeric(op, &args, lanes),
            Target::TextCompare { exact } => {
                vec![self.rt(if exact { "equal" } else { "contains" }, Lane::Int, &args)]
            }
            Target::Proven { op, .. } => {
                let instr = arithmetic(op);
                vec![Value::int(self.reg(format_args!(
                    "{instr} i64 {}, {}",
                    args[0].ir, args[1].ir
                )))]
            }
            Target::Assert => {
                self.invoke("assert", None, &args);
                vec![]
            }
            Target::Host(Host::ReadStdin) => {
                let value = self.rt("sdk_stdin", Lane::Text, &[]);
                self.nullable(value, crate::records::INPUT_TAG)
            }
            Target::Host(Host::PrintInt | Host::PrintText) => {
                self.invoke(
                    if args[0].lane == Lane::Int {
                        "print_int"
                    } else {
                        "print_text"
                    },
                    None,
                    &args,
                );
                vec![]
            }
            Target::Host(Host::PrintFloat | Host::PrintDecimal) => {
                let op = if target == Target::Host(Host::PrintFloat) {
                    standard::Op::FloatText
                } else {
                    standard::Op::DecimalText
                };
                let text = self.sdk("standard", op as i64, &args, &[Lane::Text], false);
                self.invoke("print_text", None, &text);
                self.release(&text);
                vec![]
            }
            Target::Host(Host::ReadLine) => {
                self.sdk("line", crate::records::INPUT_TAG.into(), &args, lanes, true)
            }
            Target::Host(Host::ReadFile) => {
                self.sdk("read", crate::records::FILE_TAG.into(), &args, lanes, true)
            }
            Target::Host(Host::ReadFileBytes) => self.sdk(
                "read_bytes",
                crate::records::FILE_TAG.into(),
                &args,
                lanes,
                true,
            ),
            Target::Host(Host::CreateFile) => self.sdk(
                "create",
                crate::records::FILE_TAG.into(),
                &args,
                lanes,
                true,
            ),
            Target::Host(Host::NetworkRequest) => self.sdk(
                "network",
                crate::records::NETWORK_TAG.into(),
                &args,
                lanes,
                true,
            ),
            Target::Host(Host::Standard(op)) => self.standard(op, &args, lanes),
            Target::Json(op) if self.program.compact => self.json(op, &args, lanes),
            Target::Json(op) => self.sdk("json", op as i64, &args, lanes, op.failure().is_some()),
            Target::Host(_) => unreachable!("numeric and JSON hosts use typed operations"),
        };
        self.release(&args);
        Ok(result)
    }

    pub(super) fn nullable(&mut self, value: Value, failure: i32) -> Values {
        let failed = self.reg(format_args!("icmp eq ptr {}, null", value.ir));
        vec![value, self.select(&failed, failure, 0)]
    }

    fn standard(&mut self, op: standard::Op, args: &[Value], lanes: &[Lane]) -> Values {
        use standard::Op::*;
        let (name, output) = match op {
            Starts => ("starts", Lane::Int),
            Ends => ("ends", Lane::Int),
            Blank => ("blank", Lane::Int),
            Ascii => ("ascii", Lane::Int),
            Lower => ("lower", Lane::Text),
            Upper => ("upper", Lane::Text),
            IntText => ("int_text", Lane::Text),
            Concat => ("concat", Lane::Text),
            Split => ("split", Lane::Rows),
            _ => {
                return self.sdk(
                    "standard",
                    op as i64,
                    args,
                    lanes,
                    op.contract().failure.is_some(),
                );
            }
        };
        let value = self.rt(name, output, args);
        if let Some(tag) = op.contract().failure {
            self.nullable(value, tag)
        } else {
            vec![value]
        }
    }

    fn json(&mut self, op: json::Op, args: &[Value], lanes: &[Lane]) -> Values {
        use json::Op::*;
        match op {
            Validate => {
                let tag = self.rt("json_validate", Lane::Int, args);
                self.invoke("retain", None, args);
                vec![args[0].clone(), tag]
            }
            Shape => vec![self.rt("json_shape", Lane::Int, args)],
            Field | DecodeString => {
                let name = if op == Field {
                    "json_field"
                } else {
                    "json_string"
                };
                let value = self.rt(name, Lane::Text, args);
                self.nullable(value, json::DECODE)
            }
            DecodeInt | DecodeBool => {
                let slot = self.alloca(Lane::Int);
                let name = if op == DecodeInt {
                    "json_int"
                } else {
                    "json_bool"
                };
                let status = self.rt(
                    name,
                    Lane::Int,
                    &[args[0].clone(), Value::new(Lane::Text, &slot.ir)],
                );
                vec![self.load(&slot), status]
            }
            DecodePrefix => vec![self.rt("json_prefix", Lane::Int, args)],
            DecodePath => vec![self.rt("json_path", Lane::Text, args)],
            IsNull => vec![self.rt("json_is_null", Lane::Int, args)],
            _ => {
                self.program.extended = true;
                self.sdk("json", op as i64, args, lanes, op.failure().is_some())
            }
        }
    }

    // A checked GUI project can only call the three fixed window bindings.
    // The resolver encodes numeric arguments as IntText in a string array.
    // Recover the original i64s here instead of round-tripping through text.
    fn window(&mut self, exprs: &[Expr], at: Span) -> Result<Values> {
        let denied = || {
            unsupported(
                at,
                "this native binding (expected --host gui and the reviewed window_driver plan)",
            )
        };
        let [plan, operation, array] = exprs else {
            return Err(denied());
        };
        if !self.program.gui
            || !matches!(&plan.kind, Kind::Text(p) if p == crate::llvm::WINDOW_PLAN)
        {
            return Err(denied());
        }
        let Kind::Text(name) = &operation.kind else {
            return Err(denied());
        };
        let Kind::Call {
            target: Target::Collection(Collection::Elements(Type::Text)),
            args,
            ..
        } = &array.kind
        else {
            return Err(denied());
        };
        let (symbol, inputs) = match (name.as_str(), args.as_slice()) {
            ("open", [title, host, width, height, min_width, min_height]) => {
                let mut inputs = vec![title, host];
                for expr in [width, height, min_width, min_height] {
                    let Kind::Call {
                        target: Target::Host(Host::Standard(standard::Op::IntText)),
                        args,
                        ..
                    } = &expr.kind
                    else {
                        return Err(denied());
                    };
                    inputs.push(&args[0]);
                }
                ("window_open", inputs)
            }
            ("poll", []) => ("window_poll", vec![]),
            ("apply", [command]) => ("window_apply", vec![command]),
            _ => return Err(denied()),
        };
        let args = self.arguments(inputs)?;
        let value = self.rt(symbol, Lane::Text, &args);
        self.release(&args);
        Ok(self.nullable(value, standard::NATIVE_ERROR))
    }
}

fn arithmetic(op: Op) -> &'static str {
    match op {
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Mul => "mul",
        _ => unreachable!("checked integer proof"),
    }
}
