//! Private word ABI of the precompiled host SDK. Floats retain their bit
//! patterns. Pointer lanes refer to owned objects in the caller's frame.
use super::*;
use crate::ir::Numeric;

impl Body<'_, '_> {
    pub(super) fn words(&mut self, values: &[Value], count: usize) -> Value {
        assert!(values.len() <= count);
        self.scratch = self.scratch.max(count.max(1));
        let base = Value::ptr("%scratch");
        for i in 0..count {
            let word = match values.get(i) {
                Some(v) if v.lane == Lane::Int => v.clone(),
                Some(v) => Value::int(self.reg(format_args!("ptrtoint ptr {} to i64", v.ir))),
                None => Value::int(0),
            };
            let address = self.reg(format_args!("getelementptr i64, ptr {}, i64 {i}", base.ir));
            self.store(&Value::int(address), &word);
        }
        base
    }

    pub(super) fn unpack_word(&mut self, lane: Lane, word: Value) -> Value {
        if lane == Lane::Int {
            word
        } else {
            Value::new(
                lane,
                self.reg(format_args!("inttoptr i64 {} to ptr", word.ir)),
            )
        }
    }

    pub(super) fn sdk(
        &mut self,
        name: &str,
        id: i64,
        args: &[Value],
        lanes: &[Lane],
        fails: bool,
    ) -> Values {
        let input = self.words(args, 4);
        self.sdk_output = true;
        let output = Value::ptr("%sdk_result");
        // Unwritten payloads of failed operations must have no live handles.
        self.line("store [2 x i64] zeroinitializer, ptr %sdk_result, align 8");
        let status = self.rt(
            &format!("sdk_{name}"),
            Lane::Int,
            &[Value::int(id), input, output.clone()],
        );
        let mut values = vec![];
        let n = lanes.len() - usize::from(fails);
        assert!(n <= 2);
        for (i, &lane) in lanes[..n].iter().enumerate() {
            let address = self.reg(format_args!(
                "getelementptr i64, ptr {}, i64 {i}",
                output.ir
            ));
            let word = self.load(&Value::int(address));
            values.push(self.unpack_word(lane, word));
        }
        if fails {
            values.push(status);
        }
        values
    }

    pub(super) fn float(&mut self, op: Op, args: &[Value]) -> Values {
        let x = self.reg(format_args!("bitcast i64 {} to double", args[0].ir));
        let y = self.reg(format_args!("bitcast i64 {} to double", args[1].ir));
        let instruction = match op {
            Op::Add => "fadd",
            Op::Sub => "fsub",
            Op::Mul => "fmul",
            Op::Div => "fdiv",
            Op::Equal => "fcmp oeq",
            Op::Less => "fcmp olt",
            Op::LessEqual => "fcmp ole",
            Op::Greater => "fcmp ogt",
            Op::GreaterEqual => "fcmp oge",
            Op::Floor | Op::Mod => unreachable!("verified integer operator"),
        };
        let result = self.reg(format_args!("{instruction} double {x}, {y}"));
        let n = if instruction.starts_with("fcmp") {
            self.reg(format_args!("zext i1 {result} to i64"))
        } else {
            self.reg(format_args!("bitcast double {result} to i64"))
        };
        vec![Value::int(n)]
    }

    pub(super) fn numeric(&mut self, op: Numeric, args: &[Value], lanes: &[Lane]) -> Values {
        use Numeric::*;
        let (name, option, fails) = match op {
            FloatToInt { round } => ("float_int", i64::from(round), true),
            IntToFloat { round: false } => ("int_float", 0, true),
            IntToFloat { round: true } => {
                let f = self.reg(format_args!("sitofp i64 {} to double", args[0].ir));
                return vec![Value::int(
                    self.reg(format_args!("bitcast double {f} to i64")),
                )];
            }
            IntToDecimal => ("int_decimal", 0, false),
            FloatToDecimal { round } => ("float_decimal", i64::from(round), true),
            DecimalToInt { round } => ("decimal_int", i64::from(round), true),
            DecimalToFloat { round } => ("decimal_float", i64::from(round), !round),
            DecimalArithmetic { operation, scale } => (
                "arithmetic",
                (i64::from(scale) << 32) | i64::from(operation),
                true,
            ),
            DecimalCompare(op) => {
                let cmp = self.sdk("compare", 0, args, &[Lane::Int], false);
                return self.binary(op, &[cmp[0].clone(), Value::int(0)]);
            }
        };
        self.sdk(name, option, args, lanes, fails)
    }
}
