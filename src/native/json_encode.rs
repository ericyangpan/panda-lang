// Included in the native JSON module. Only scalar, array and explicitly
// derived operations may write directly to this private destination.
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
        if LIMIT - w.output.len() < 20 {
            return w.literal(&self.to_string());
        }
        write!(w.output, "{self}").ok()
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
