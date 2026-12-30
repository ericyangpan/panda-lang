// Included in the native JSON module for checked wire layouts.
pub(super) struct Writer {
    output: String,
    items: usize,
}

pub(super) trait WireEncode {
    const HINT: usize;
    fn emit(&self, w: &mut Writer, depth: usize) -> Option<()>;
}

pub(super) fn encode(value: &impl WireEncode) -> Option<String> {
    let mut writer = Writer {
        output: String::new(),
        items: 0,
    };
    writer.value(value, 0)?;
    Some(writer.output)
}

impl Writer {
    fn literal(&mut self, text: &str) -> Option<()> {
        if text.len() > LIMIT - self.output.len() {
            return None;
        }
        self.output.push_str(text);
        Some(())
    }

    fn value(&mut self, item: &impl WireEncode, depth: usize) -> Option<()> {
        if self.items == MAX_ITEMS || depth > DEPTH {
            return None;
        }
        self.items += 1;
        item.emit(self, depth)
    }

    // The dense columns share insertion order. A key is a member name,
    // so only its value consumes a document item and a depth step.
    fn object<T: WireEncode>(
        &mut self,
        keys: &super::Data<super::Text>,
        values: &super::Data<T>,
        depth: usize,
    ) -> Option<()> {
        let keys = keys.0.borrow();
        let values = values.0.borrow();
        if keys.len() != values.len() || keys.len() > MAX_ITEMS - self.items {
            return None;
        }
        let size = keys.len().saturating_mul(T::HINT + 4).saturating_add(2);
        self.output.reserve(size.min(LIMIT - self.output.len()));
        self.literal("{")?;
        for (i, (name, value)) in keys.iter().zip(values.iter()).enumerate() {
            if i != 0 {
                self.literal(",")?;
            }
            name.emit(self, depth)?;
            self.literal(":")?;
            self.value(value, depth + 1)?;
        }
        self.literal("}")
    }
}

impl<T: WireEncode> WireEncode for super::Data<T> {
    const HINT: usize = 2;

    fn emit(&self, w: &mut Writer, depth: usize) -> Option<()> {
        let rows = self.0.borrow();
        if rows.len() > MAX_ITEMS - w.items {
            return None;
        }
        let bytes = rows.len().saturating_mul(T::HINT + 1).saturating_add(2);
        w.output.reserve(bytes.min(LIMIT - w.output.len()));
        w.literal("[")?;
        for (i, row) in rows.iter().enumerate() {
            if i != 0 {
                w.literal(",")?;
            }
            w.value(row, depth + 1)?;
        }
        w.literal("]")
    }
}

impl WireEncode for super::Text {
    const HINT: usize = 8;
    fn emit(&self, w: &mut Writer, _: usize) -> Option<()> {
        quote_into(&mut w.output, self.as_str(), LIMIT).then_some(())
    }
}

impl WireEncode for i64 {
    const HINT: usize = 4;
    fn emit(&self, w: &mut Writer, _: usize) -> Option<()> {
        const PAIRS: [[u8; 2]; 100] = {
            let mut pairs = [[0; 2]; 100];
            let mut i = 0;
            while i < 100 {
                pairs[i] = [b'0' + i as u8 / 10, b'0' + i as u8 % 10];
                i += 1;
            }
            pairs
        };

        // The sign and magnitude of i64::MIN fit in 20 bytes. Write four
        // digits per step, retaining zero padding only in trailing groups.
        let mut digits = [0; 20];
        let mut start = digits.len();
        let mut n = self.unsigned_abs();
        while n >= 10_000 {
            let group = (n % 10_000) as usize;
            n /= 10_000;
            start -= 4;
            digits[start..start + 2].copy_from_slice(&PAIRS[group / 100]);
            digits[start + 2..start + 4].copy_from_slice(&PAIRS[group % 100]);
        }
        if n >= 100 {
            start -= 2;
            digits[start..start + 2].copy_from_slice(&PAIRS[(n % 100) as usize]);
            n /= 100;
        }
        start -= 2;
        digits[start..start + 2].copy_from_slice(&PAIRS[n as usize]);
        if n < 10 {
            start += 1;
        }
        if *self < 0 {
            start -= 1;
            digits[start] = b'-';
        }
        w.literal(std::str::from_utf8(&digits[start..]).ok()?)
    }
}

impl WireEncode for bool {
    const HINT: usize = 4;
    fn emit(&self, w: &mut Writer, _: usize) -> Option<()> {
        w.literal(if *self { "true" } else { "false" })
    }
}

impl WireEncode for f64 {
    const HINT: usize = 8;
    fn emit(&self, w: &mut Writer, _: usize) -> Option<()> {
        if !self.is_finite() {
            return None;
        }
        w.literal(&numbers::float_text(*self))
    }
}

impl WireEncode for Decimal {
    const HINT: usize = 8;
    fn emit(&self, w: &mut Writer, _: usize) -> Option<()> {
        w.literal(&self.to_string())
    }
}
