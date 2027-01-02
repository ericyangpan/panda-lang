use super::*;

impl<'a, 'm> Body<'a, 'm> {
    pub(super) fn emit(program: &'a mut Program<'m>, id: usize, out: &mut String) -> Result<()> {
        let module = program.module;
        let function = &module.functions[id];
        let at = function
            .body
            .first()
            .map_or(Span { start: 0, end: 0 }, |e| e.span);
        let mut returns = layout(module, function.result, at)?;
        if function.fails {
            returns.push(Lane::Int);
        }
        let mut body = Body {
            program,
            function,
            locals: vec![],
            returns,
            frame: String::new(),
            scratch: 0,
            sdk_output: false,
            code: String::new(),
            next: 0,
            live: true,
            loops: vec![],
            temps: vec![],
        };
        let mut params = vec![];
        for (i, &ty) in function.locals.iter().enumerate() {
            let lanes = layout(module, ty, at)?;
            let mut slots = vec![];
            for lane in lanes {
                if direct(function, i) {
                    let name = format!("%a{}", params.len());
                    params.push(format!("ptr {name}"));
                    slots.push(Value::new(lane, name));
                    continue;
                }
                let slot = body.alloca(lane);
                let initial = if i < function.params.len() {
                    let arg = Value::new(lane, format!("%a{}", params.len()));
                    params.push(arg.typed());
                    arg
                } else {
                    lane.zero()
                };
                body.store(&slot, &initial);
                slots.push(slot);
            }
            body.locals.push(slots);
        }
        for &i in &function.mutable_params {
            if !direct(function, i) {
                for j in 0..body.locals[i].len() {
                    params.push(format!("ptr %write{i}_{j}"));
                }
            }
        }
        let mut result = body.block(&function.body)?;
        if body.live {
            if function.fails {
                result.push(Value::int(0));
            }
            body.finish(result, true);
        }
        if body.scratch != 0 {
            writeln!(
                body.frame,
                "  %scratch = alloca i64, i64 {}, align 8",
                body.scratch
            )
            .unwrap();
        }
        if body.sdk_output {
            body.frame
                .push_str("  %sdk_result = alloca i64, i64 2, align 8\n");
        }
        writeln!(
            out,
            "\ndefine internal {} @f{id}({}) {{\nentry:\n{}{}\n}}",
            result_type(&body.returns),
            params.join(", "),
            body.frame,
            body.code
        )
        .unwrap();
        Ok(())
    }

    pub(super) fn id(&mut self) -> usize {
        let n = self.next;
        self.next += 1;
        n
    }

    pub(super) fn line(&mut self, line: impl std::fmt::Display) {
        debug_assert!(self.live);
        writeln!(self.code, "  {line}").unwrap();
    }

    pub(super) fn reg(&mut self, line: impl std::fmt::Display) -> String {
        let id = self.id();
        self.line(format_args!("%r{id} = {line}"));
        format!("%r{id}")
    }

    pub(super) fn alloca(&mut self, lane: Lane) -> Value {
        let id = self.id();
        writeln!(self.frame, "  %v{id} = alloca {}", lane.ty()).unwrap();
        Value::new(lane, format!("%v{id}"))
    }

    pub(super) fn load(&mut self, slot: &Value) -> Value {
        let ir = self.reg(format_args!("load {}, ptr {}", slot.lane.ty(), slot.ir));
        Value::new(slot.lane, ir)
    }

    pub(super) fn store(&mut self, slot: &Value, value: &Value) {
        debug_assert_eq!(slot.lane, value.lane);
        self.line(format_args!("store {}, ptr {}", value.typed(), slot.ir));
    }

    pub(super) fn release(&mut self, values: &[Value]) {
        for v in values.iter().filter(|v| v.lane != Lane::Int) {
            self.program
                .imports
                .insert("declare void @p_drop(ptr, i64)".into());
            self.line(format_args!(
                "call void @p_drop(ptr {}, i64 {})",
                v.ir,
                u8::from(v.lane == Lane::Rows)
            ));
        }
    }

    fn release_temps(&mut self, keep: usize) {
        for i in keep..self.temps.len() {
            self.release(&[self.temps[i].clone()]);
        }
    }

    fn assign(&mut self, slot: usize, offset: usize, values: &[Value]) {
        for (lane, value) in values.iter().enumerate() {
            let address = self.locals[slot][offset + lane].clone();
            if address.lane != Lane::Int {
                let old = self.load(&address);
                self.release(&[old]);
            }
            self.store(&address, value);
        }
    }

    fn read(&mut self, place: Place, moved: bool) -> Values {
        let n = self.program.module.scalars(&place.ty).len();
        let mut values = vec![];
        for i in place.offset..place.offset + n {
            let slot = self.locals[place.slot][i].clone();
            let v = self.load(&slot);
            if slot.lane != Lane::Int {
                if moved {
                    self.store(&slot, &slot.lane.zero());
                } else {
                    self.program
                        .imports
                        .insert("declare void @p_retain(ptr)".into());
                    self.line(format_args!("call void @p_retain(ptr {})", v.ir));
                }
            }
            values.push(v);
        }
        values
    }

    fn finish(&mut self, values: Values, success: bool) {
        self.release_temps(0);
        for i in 0..self.locals.len() {
            if direct(self.function, i) {
                continue;
            }
            let write = success && self.function.mutable_params.contains(&i);
            for j in 0..self.locals[i].len() {
                let slot = self.locals[i][j].clone();
                if write {
                    let destination = Value::new(slot.lane, format!("%write{i}_{j}"));
                    if slot.lane != Lane::Int {
                        let old = self.load(&destination);
                        self.release(&[old]);
                    }
                    let value = self.load(&slot);
                    self.store(&destination, &value);
                } else if slot.lane != Lane::Int {
                    let old = self.load(&slot);
                    self.release(&[old]);
                }
            }
        }
        debug_assert_eq!(self.returns.len(), values.len());
        match values.as_slice() {
            [] => self.line("ret void"),
            [v] => self.line(format_args!("ret {}", v.typed())),
            _ => {
                let ty = result_type(&self.returns);
                let mut aggregate = "poison".to_owned();
                for (i, v) in values.iter().enumerate() {
                    aggregate = self.reg(format_args!(
                        "insertvalue {ty} {aggregate}, {}, {i}",
                        v.typed()
                    ));
                }
                self.line(format_args!("ret {ty} {aggregate}"));
            }
        }
        self.live = false;
    }

    fn fail(&mut self, tag: Value) {
        debug_assert!(self.function.fails);
        let mut result: Values = self.returns.iter().map(|l| l.zero()).collect();
        *result.last_mut().unwrap() = tag;
        self.finish(result, false);
    }

    fn label(&mut self) -> String {
        format!("b{}", self.id())
    }

    fn mark(&mut self, label: &str) {
        debug_assert!(!self.live);
        writeln!(self.code, "{label}:").unwrap();
        self.live = true;
    }

    fn jump(&mut self, label: &str) {
        self.line(format_args!("br label %{label}"));
        self.live = false;
    }

    fn branch(&mut self, test: &str, yes: &str, no: &str) {
        self.line(format_args!("br i1 {test}, label %{yes}, label %{no}"));
        self.live = false;
    }

    fn join(&mut self, lanes: &[Lane]) -> Join {
        Join {
            label: self.label(),
            slots: lanes.iter().map(|&lane| self.alloca(lane)).collect(),
        }
    }

    // Scratch slots transfer ownership from one predecessor to the join.
    // Unlike locals they never own an additional reference.
    fn go(&mut self, join: &Join, values: Values) {
        if self.live {
            debug_assert_eq!(join.slots.len(), values.len());
            for (slot, value) in join.slots.iter().zip(&values) {
                self.store(slot, value);
            }
            self.jump(&join.label);
        }
    }

    fn merge(&mut self, join: &Join) -> Values {
        self.mark(&join.label);
        join.slots.iter().map(|slot| self.load(slot)).collect()
    }

    fn arm(&mut self, block: &Block, join: &Join) -> Result<()> {
        let values = self.block(block)?;
        self.go(join, values);
        Ok(())
    }

    fn block(&mut self, block: &Block) -> Result<Values> {
        let mut values = vec![];
        for expr in block {
            if !self.live {
                break;
            }
            self.release(&values);
            values = self.expr(expr)?;
        }
        Ok(values)
    }

    pub(super) fn arguments<'e>(
        &mut self,
        args: impl IntoIterator<Item = &'e Expr>,
    ) -> Result<Values> {
        let mark = self.temps.len();
        let mut result = vec![];
        for arg in args {
            let values = self.expr(arg)?;
            self.temps
                .extend(values.iter().filter(|v| v.lane != Lane::Int).cloned());
            result.extend(values);
        }
        self.temps.truncate(mark);
        Ok(result)
    }

    fn one(&mut self, expr: &Expr) -> Result<Value> {
        let mut values = self.expr(expr)?;
        debug_assert_eq!(values.len(), 1);
        Ok(values.pop().unwrap())
    }

    pub(super) fn expr(&mut self, expr: &Expr) -> Result<Values> {
        let at = expr.span;
        let lanes = match expr.ty {
            Ty::Value(ty) => layout(self.program.module, ty, at)?,
            Ty::Never => vec![],
        };
        let values = match &expr.kind {
            Kind::Int(n) => vec![Value::int(n)],
            Kind::Float(n) => vec![Value::int(*n as i64)],
            Kind::Decimal(n) => vec![Value::int(*n as i64), Value::int((*n >> 64) as i64)],
            Kind::Bool(b) => vec![Value::int(u8::from(*b))],
            Kind::Tag(t) => vec![Value::int(t)],
            Kind::Text(text) => vec![self.program.literal(text)],
            Kind::Array(items) => self.integer_array(items),
            Kind::Unit => vec![],
            Kind::Get(p) | Kind::Borrow(p) => self.read(*p, false),
            Kind::Move(p) => self.read(*p, true),
            Kind::Set(p, rhs) => {
                let values = self.expr(rhs)?;
                self.assign(p.slot, p.offset, &values);
                vec![]
            }
            Kind::Field(record, start) => {
                let values = self.expr(record)?;
                let end = start + lanes.len();
                self.release(&values[..*start]);
                self.release(&values[end..]);
                values[*start..end].to_vec()
            }
            Kind::Binary(op, left, right) => {
                let args = self.arguments([left.as_ref(), right.as_ref()])?;
                if left.ty == Ty::Value(Type::Float) {
                    self.float(*op, &args)
                } else {
                    self.binary(*op, &args)
                }
            }
            Kind::Call {
                target,
                args,
                writes,
            } => self.call(*target, args, writes, &lanes, at)?,
            Kind::Sequence(block) => self.block(block)?,
            Kind::Discard(inner) => {
                let values = self.expr(inner)?;
                self.release(&values);
                vec![]
            }
            Kind::Try(inner) => {
                let mut payload = self.expr(inner)?;
                let tag = payload.pop().unwrap();
                let test = self.reg(format_args!("icmp eq i64 {}, 0", tag.ir));
                let (ok, err) = (self.label(), self.label());
                self.branch(&test, &ok, &err);
                self.mark(&err);
                self.release(&payload);
                self.fail(tag);
                self.mark(&ok);
                payload
            }
            Kind::Fail(inner) => {
                let tag = self.one(inner)?;
                self.fail(tag);
                vec![]
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                let value = self.one(condition)?;
                let test = self.reg(format_args!("icmp ne i64 {}, 0", value.ir));
                let (yes, no, join) = (self.label(), self.label(), self.join(&lanes));
                self.branch(&test, &yes, &no);
                self.mark(&yes);
                self.arm(then, &join)?;
                self.mark(&no);
                self.arm(otherwise, &join)?;
                self.merge(&join)
            }
            Kind::Switch {
                value,
                arms,
                fallback,
            } => {
                let raw = self.one(value)?;
                let tag = self.class(&raw);
                let (other, join) = (self.label(), self.join(&lanes));
                let labels: Vec<_> = arms.iter().map(|_| self.label()).collect();
                self.line(format_args!("switch i64 {}, label %{other} [", tag.ir));
                for ((case, _), label) in arms.iter().zip(&labels) {
                    self.line(format_args!("  i64 {case}, label %{label}"));
                }
                self.line("]");
                self.live = false;
                for ((_, block), label) in arms.iter().zip(&labels) {
                    self.mark(label);
                    self.arm(block, &join)?;
                }
                self.mark(&other);
                self.arm(fallback, &join)?;
                self.merge(&join)
            }
            Kind::Match {
                value,
                slot,
                error_slot,
                ok,
                err,
            } => {
                let mut payload = self.expr(value)?;
                let tag = payload.pop().unwrap();
                let test = self.reg(format_args!("icmp eq i64 {}, 0", tag.ir));
                let (yes, no, join) = (self.label(), self.label(), self.join(&lanes));
                self.branch(&test, &yes, &no);
                self.mark(&yes);
                if let Some(i) = slot {
                    self.assign(*i, 0, &payload);
                } else {
                    self.release(&payload);
                }
                self.arm(ok, &join)?;
                self.mark(&no);
                self.release(&payload);
                if let Some(i) = error_slot {
                    self.assign(*i, 0, &[tag]);
                }
                self.arm(err, &join)?;
                self.merge(&join)
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => self.repeat(control, body, otherwise, &lanes)?,
            Kind::Break(value) => {
                let values = if let Some(v) = value {
                    self.expr(v)?
                } else {
                    vec![]
                };
                let loop_ = self.loops.last().unwrap();
                let exit = loop_.exit.clone();
                self.release_temps(loop_.keep);
                self.go(&exit, values);
                vec![]
            }
            Kind::Continue => {
                let loop_ = self.loops.last().unwrap();
                let advance = loop_.advance.clone();
                self.release_temps(loop_.keep);
                self.jump(&advance);
                vec![]
            }
            Kind::Unreachable => {
                // Bundled collection invariants have no recoverable failure.
                self.program
                    .imports
                    .insert("declare void @llvm.trap()".into());
                self.line("call void @llvm.trap()");
                vec![]
            }
        };
        if self.live && expr.ty == Ty::Never {
            self.line("unreachable");
            self.live = false;
        }
        debug_assert!(!self.live || lanes.iter().copied().eq(values.iter().map(|v| v.lane)));
        Ok(values)
    }

    fn repeat(
        &mut self,
        control: &Loop,
        body: &Block,
        otherwise: &Block,
        lanes: &[Lane],
    ) -> Result<Values> {
        let (top, enter, done, exit) = (self.label(), self.label(), self.label(), self.join(lanes));
        let iterable = if let Loop::For(slot, source) = control {
            // Iterating words directly keeps the original text alive in
            // the same temporary slot as a normal loop's array snapshot.
            let (values, limit) = if let Some(text) = source.word_source() {
                (self.one(text)?, None)
            } else {
                let values = self.one(source)?;
                let n = self.rt("len", Lane::Int, std::slice::from_ref(&values));
                (values, Some(n))
            };
            let counter = self.alloca(Lane::Int);
            self.store(&counter, &Value::int(0));
            self.temps.push(values.clone());
            Some((*slot, source.ty, values, limit, counter))
        } else {
            None
        };
        self.jump(&top);
        self.mark(&top);
        if let Some((slot, ty, values, limit, counter)) = &iterable {
            let item = if let Some(n) = limit {
                let index = self.load(counter);
                let test = self.reg(format_args!("icmp ult i64 {}, {}", index.ir, n.ir));
                self.branch(&test, &enter, &done);
                self.mark(&enter);
                let item = self.element(*ty, &[values.clone(), index.clone()])?;
                let step = if matches!(ty, Ty::Value(Type::Scalars | Type::Graphemes)) {
                    self.rt("len", Lane::Int, &item)
                } else {
                    Value::int(1)
                };
                let next = self.reg(format_args!("add i64 {}, {}", index.ir, step.ir));
                self.store(counter, &Value::int(next));
                item
            } else {
                let mut args = vec![values.clone(), Value::ptr(&counter.ir)];
                args.extend(self.program.whitespace());
                let word = self.rt("next_word", Lane::Text, &args);
                let found = self.reg(format_args!("icmp ne ptr {}, null", word.ir));
                self.branch(&found, &enter, &done);
                self.mark(&enter);
                vec![word]
            };
            self.assign(*slot, 0, &item);
        } else if let Loop::While(test) = control {
            let value = self.one(test)?;
            let test = self.reg(format_args!("icmp ne i64 {}, 0", value.ir));
            self.branch(&test, &enter, &done);
            self.mark(&enter);
        }
        self.loops.push(Repeat {
            exit: exit.clone(),
            advance: top.clone(),
            keep: self.temps.len(),
        });
        let tail = self.block(body)?;
        self.loops.pop();
        if self.live {
            self.release(&tail);
            self.jump(&top);
        }
        if !matches!(control, Loop::Forever) {
            self.mark(&done);
            self.arm(otherwise, &exit)?;
        }
        let result = self.merge(&exit);
        if iterable.is_some() {
            let source = self.temps.pop().unwrap();
            self.release(&[source]);
        }
        Ok(result)
    }
}
