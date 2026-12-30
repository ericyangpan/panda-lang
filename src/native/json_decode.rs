// Included in the native JSON module. A miss replays the original checked
// implementation on the untouched input for precise error diagnostics.
use super::{decimal, Data, Text};

pub(super) trait WireDecode: Sized {
    fn read(p: &mut Parser<'_>, depth: usize) -> Option<Self>;
}

pub(super) fn decode<T: WireDecode>(source: &str) -> Option<T> {
    if source.len() > LIMIT {
        return None;
    }
    let mut parser = Parser::new(source);
    let result = parser.typed(0)?;
    parser.ws();
    (parser.pos == source.len()).then_some(result)
}

impl<'a> Parser<'a> {
    fn typed<T: WireDecode>(&mut self, depth: usize) -> Option<T> {
        self.enter(depth).ok()?;
        self.ws();
        T::read(self, depth)
    }

    fn separator(&mut self, byte: u8) -> Option<()> {
        self.ws();
        self.take(byte).then_some(())
    }

    fn literal(&mut self, token: &str) -> bool {
        if self.source.as_bytes()[self.pos..].starts_with(token.as_bytes()) {
            self.pos += token.len();
            true
        } else {
            false
        }
    }
}

impl<T: WireDecode + Clone> WireDecode for super::Data<T> {
    fn read(p: &mut Parser<'_>, depth: usize) -> Option<Self> {
        p.take(b'[').then_some(())?;
        p.ws();
        let mut rows = Vec::new();
        if !p.take(b']') {
            loop {
                rows.push(p.typed(depth + 1)?);
                p.ws();
                if p.take(b']') {
                    break;
                }
                p.take(b',').then_some(())?;
            }
        }
        Some(Self::from(rows))
    }
}

impl WireDecode for super::Text {
    fn read(p: &mut Parser<'_>, _: usize) -> Option<Self> {
        Some(match p.string().ok()? {
            Cow::Borrowed(text) => Self::Fragment(text.into()),
            Cow::Owned(text) => Self::Owned(super::Rc::new(text)),
        })
    }
}

impl WireDecode for bool {
    fn read(p: &mut Parser<'_>, _: usize) -> Option<Self> {
        if p.literal("true") {
            Some(true)
        } else if p.literal("false") {
            Some(false)
        } else {
            None
        }
    }
}

impl WireDecode for i64 {
    fn read(p: &mut Parser<'_>, _: usize) -> Option<Self> {
        p.integer().ok()
    }
}

impl WireDecode for f64 {
    fn read(p: &mut Parser<'_>, _: usize) -> Option<Self> {
        float_token(p.number().ok()?).ok()
    }
}

impl WireDecode for Decimal {
    fn read(p: &mut Parser<'_>, _: usize) -> Option<Self> {
        decimal_token(p.number().ok()?).ok()
    }
}
