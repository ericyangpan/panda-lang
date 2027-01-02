use super::*;
use crate::{ir::KEY_STAGES, records::BOUNDS_TAG, unicode};

impl Program<'_> {
    fn row_layout(&mut self, item: Type, at: Span) -> Result<Value> {
        let fields: String = layout(self.module, item, at)?
            .into_iter()
            .map(|lane| match lane {
                Lane::Int => 'i',
                Lane::Text => 't',
                Lane::Rows => 'r',
            })
            .collect();
        Ok(self.literal(&fields))
    }

    // Typed constants let LLVM choose the target's byte order. Tables are
    // emitted once and only for reachable Unicode operations.
    fn table(&mut self, name: &str, ty: &str, values: &[impl std::fmt::Display]) -> Value {
        let mut data = format!(
            "@{name} = private unnamed_addr constant [{} x {ty}] [",
            values.len()
        );
        for (i, value) in values.iter().enumerate() {
            if i != 0 {
                data.push_str(", ");
            }
            write!(data, "{ty} {value}").unwrap();
        }
        data.push(']');
        self.imports.insert(data);
        Value::ptr(format!("@{name}"))
    }

    fn graphemes(&mut self) -> [Value; 4] {
        let t = unicode::tables();
        [
            self.table("grapheme_ranges", "i32", &t.ranges),
            Value::int(t.ranges.len()),
            self.table("grapheme_edges", "i8", &t.edges),
            Value::int(t.classes),
        ]
    }

    pub(super) fn whitespace(&mut self) -> [Value; 3] {
        let t = unicode::spaces();
        [
            self.table("space_indices", "i8", &t.indices),
            Value::int(t.indices.len()),
            self.table("space_masks", "i32", &t.masks),
        ]
    }
}

impl Body<'_, '_> {
    pub(super) fn integer_array(&mut self, items: &[i64]) -> Values {
        // The program visits functions in a fixed order. Each definition
        // consumes one new global name, even for repeated literals. LLVM
        // may coalesce equal unnamed constants.
        let name = format!("int_elements_{}", self.program.imports.len());
        let data = self.program.table(&name, "i64", items);
        let descriptor = self.program.literal("i");
        vec![self.rt(
            "elements",
            Lane::Rows,
            &[descriptor, Value::int(items.len()), data],
        )]
    }

    fn elements(&mut self, item: Type, values: Values, count: usize, at: Span) -> Result<Values> {
        let descriptor = self.program.row_layout(item, at)?;
        // Each initialized cell transfers its reference into the new array.
        let row = self.words(&values, values.len().max(1));
        Ok(vec![self.rt(
            "elements",
            Lane::Rows,
            &[descriptor, Value::int(count), row],
        )])
    }

    pub(super) fn element(&mut self, ty: Ty, args: &[Value]) -> Result<Values> {
        let Ty::Value(source) = ty else {
            unreachable!()
        };
        let value = match source {
            Type::BufferByte | Type::ViewByte => self.rt("byte", Lane::Int, args),
            Type::Scalars => self.rt("scalar", Lane::Text, args),
            Type::Graphemes => {
                let mut operands = args.to_vec();
                operands.extend(self.program.graphemes());
                self.rt("grapheme", Lane::Text, &operands)
            }
            _ => {
                let item = source.row_element(&self.program.module.elements).unwrap();
                let fields = layout(self.program.module, item, Span { start: 0, end: 0 })?;
                let mut result = vec![];
                for (i, lane) in fields.into_iter().enumerate() {
                    let word = self.rt(
                        "cell",
                        Lane::Int,
                        &[args[0].clone(), args[1].clone(), Value::int(i)],
                    );
                    result.push(self.unpack_word(lane, word));
                }
                return Ok(result);
            }
        };
        Ok(vec![value])
    }

    fn key_hash(&mut self, args: &[Value]) -> Value {
        if args[0].lane == Lane::Text {
            return self.rt("hash_text", Lane::Int, args);
        }
        let mut bits = args[0].ir.clone();
        for (shift, multiplier) in KEY_STAGES {
            let high = self.reg(format_args!("lshr i64 {bits}, {shift}"));
            bits = self.reg(format_args!("xor i64 {bits}, {high}"));
            if multiplier != 1 {
                bits = self.reg(format_args!("mul i64 {bits}, {multiplier}"));
            }
        }
        Value::int(self.reg(format_args!("and i64 {bits}, 4294967295")))
    }

    fn modify(
        &mut self,
        operation: Collection,
        slot: Place,
        operands: &[Expr],
        lanes: &[Lane],
    ) -> Result<Values> {
        // The first argument is a verified exclusive loan. Evaluate all
        // other operands before touching the slot. A spurious retain here
        // would force a full copy on every append.
        let args = self.arguments(operands)?;
        let address = self.locals[slot.slot][slot.offset].clone();
        let exclusive = Value::int(u8::from(slot.ty.exclusive()));
        let result = match operation {
            Collection::Append => {
                let (reserve, item) = args.split_last().unwrap();
                let row = self.words(item, item.len().max(1));
                // Append consumes the item, including an exclusive buffer.
                self.invoke("append", None, &[address, row, reserve.clone()]);
                return Ok(vec![]);
            }
            Collection::PopOwned => {
                let value = self.rt("pop", lanes[0], &[address]);
                self.nullable(value, 1)
            }
            Collection::TrimLast => {
                self.invoke("trim", None, &[address, args[0].clone()]);
                vec![]
            }
            Collection::Write => {
                let ok = if slot.ty.byte_storage() {
                    let buffer = self.load(&address);
                    self.rt(
                        "write_byte",
                        Lane::Int,
                        &[buffer, args[0].clone(), args[1].clone()],
                    )
                } else {
                    let row = self.words(&args[1..], (args.len() - 1).max(1));
                    self.rt(
                        "write",
                        Lane::Int,
                        &[address, args[0].clone(), row, exclusive],
                    )
                };
                let test = self.reg(format_args!("icmp ne i64 {}, 0", ok.ir));
                vec![self.select(&test, 0, BOUNDS_TAG)]
            }
            Collection::Fill => {
                let row = self.words(&args, args.len().max(1));
                self.invoke("fill", None, &[address, row, exclusive]);
                vec![]
            }
            _ => unreachable!("verified writable operation"),
        };
        self.release(&args);
        Ok(result)
    }

    pub(super) fn collection(
        &mut self,
        op: Collection,
        exprs: &[Expr],
        writes: &[Place],
        lanes: &[Lane],
        at: Span,
    ) -> Result<Values> {
        use Collection::*;
        if let [slot] = writes {
            return self.modify(op, *slot, &exprs[1..], lanes);
        }
        if op == Length
            && let Some(text) = exprs[0].word_source()
        {
            let input = self.expr(text)?;
            let mut operands = input.clone();
            operands.extend(self.program.whitespace());
            let count = self.rt("word_count", Lane::Int, &operands);
            self.release(&input);
            return Ok(vec![count]);
        }
        let args = self.arguments(exprs)?;
        let result = match op {
            Elements(item) => return self.elements(item, args, exprs.len(), at),
            Allocate { ty, checked } => {
                let buffer = if ty == Type::BufferByte {
                    self.rt("bytes", Lane::Text, &args)
                } else {
                    let item = ty.row_element(&self.program.module.elements).unwrap();
                    let descriptor = self.program.row_layout(item, at)?;
                    let initial = if exprs.len() == 1 {
                        Value::ptr("null")
                    } else {
                        self.words(&args[1..], (args.len() - 1).max(1))
                    };
                    self.rt("rows", Lane::Rows, &[descriptor, args[0].clone(), initial])
                };
                if checked {
                    self.nullable(buffer, BOUNDS_TAG)
                } else {
                    vec![buffer]
                }
            }
            Freeze | View => return Ok(args),
            Thaw => return Ok(vec![self.rt("thaw", Lane::Rows, &args)]),
            Length => vec![self.rt("len", Lane::Int, &args)],
            Read => {
                let n = self.rt("len", Lane::Int, &args[..1]);
                let absent = self.reg(format_args!("icmp uge i64 {}, {}", args[1].ir, n.ir));
                let mut item = self.element(exprs[0].ty, &args)?;
                item.push(self.select(&absent, 1, 0));
                item
            }
            Slice => {
                // A checked slice cannot escape this invocation. Its source
                // stays live through every use, including nested slices.
                let id = self.id();
                writeln!(self.frame, "  %view{id} = alloca i64, i64 4, align 8").unwrap();
                let mut operands = args.clone();
                operands.push(Value::ptr(format!("%view{id}")));
                let view = self.rt("slice", lanes[0], &operands);
                self.nullable(view, BOUNDS_TAG)
            }
            Count if exprs[0].ty == Ty::Value(Type::Graphemes) => {
                let mut operands = args.clone();
                operands.extend(self.program.graphemes());
                vec![self.rt("grapheme_count", Lane::Int, &operands)]
            }
            Count => vec![self.rt("count", Lane::Int, &args)],
            Words => {
                let mut operands = args.clone();
                operands.extend(self.program.whitespace());
                vec![self.rt("words", Lane::Rows, &operands)]
            }
            KeyHash => vec![self.key_hash(&args)],
            KeyEqual if args[0].lane == Lane::Text => vec![self.rt("equal", Lane::Int, &args)],
            KeyEqual => self.binary(Op::Equal, &args),
            Write | Fill | TrimLast | Append | PopOwned => {
                unreachable!("verified writable operation")
            }
        };
        self.release(&args);
        Ok(result)
    }
}
