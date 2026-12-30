//! The host codec handles wire syntax and scalar conversions. Panda code
//! selects fields, validates refinements and constructs values.
use crate::{decimal::Decimal, numbers};
use std::{collections::BTreeMap, fmt::Write, ops::Range};

pub const DECODE: i32 = 10;
pub const ENCODE: i32 = 11;
const LIMIT: usize = 16 * 1024 * 1024;
const MAX_ITEMS: usize = 65_536;
const DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Text,
    IntArray,
    TextArray,
    Int,
    Index,
    Float,
    Bool,
    Decimal,
    DecodeError,
    EncodeError,
    Unit,
}

/// The discriminants and argument order are shared with the Node adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Op {
    Validate = 1,
    CheckEncoding,
    Shape,
    Field,
    Concat,
    DecodeInt,
    DecodeBool,
    DecodeFloat,
    DecodeDecimal,
    DecodeString,
    EncodeInt,
    EncodeBool,
    EncodeFloat,
    EncodeDecimal,
    EncodeString,
    DecodePrefix,
    EncodePrefix,
    DecodePath,
    EncodePath,
    DecodeIntArray,
    DecodeTextArray,
    EncodeIntArray,
    EncodeTextArray,
    DecodeItems,
    EncodeItems,
    DecodeIndex,
    EncodeIndex,
    DecodeKeys,
    DecodeValues,
    EncodeEntries,
    IsNull,
}
pub const OPS: &[Op] = &[
    Op::Validate,
    Op::CheckEncoding,
    Op::Shape,
    Op::Field,
    Op::Concat,
    Op::DecodeInt,
    Op::DecodeBool,
    Op::DecodeFloat,
    Op::DecodeDecimal,
    Op::DecodeString,
    Op::EncodeInt,
    Op::EncodeBool,
    Op::EncodeFloat,
    Op::EncodeDecimal,
    Op::EncodeString,
    Op::DecodePrefix,
    Op::EncodePrefix,
    Op::DecodePath,
    Op::EncodePath,
    Op::DecodeIntArray,
    Op::DecodeTextArray,
    Op::EncodeIntArray,
    Op::EncodeTextArray,
    Op::DecodeItems,
    Op::EncodeItems,
    Op::DecodeIndex,
    Op::EncodeIndex,
    Op::DecodeKeys,
    Op::DecodeValues,
    Op::EncodeEntries,
    Op::IsNull,
];
impl Op {
    pub fn inputs(self) -> &'static [Lane] {
        use Lane::*;
        use Op::*;
        match self {
            Validate | CheckEncoding | DecodeString | EncodeString | DecodeInt | DecodeBool
            | DecodeFloat | DecodeDecimal | DecodeIntArray | DecodeTextArray | DecodeItems
            | DecodeKeys | DecodeValues | IsNull => &[Text],
            EncodeIntArray => &[IntArray],
            EncodeTextArray | EncodeItems | EncodeEntries => &[TextArray],
            DecodeIndex => &[DecodeError, Index],
            EncodeIndex => &[EncodeError, Index],
            Shape | Field | Concat => &[Text, Text],
            EncodeInt => &[Int],
            EncodeBool => &[Bool],
            EncodeFloat => &[Float],
            EncodeDecimal => &[Decimal],
            DecodePrefix => &[DecodeError, Text],
            EncodePrefix => &[EncodeError, Text],
            DecodePath => &[DecodeError],
            EncodePath => &[EncodeError],
        }
    }
    pub fn output(self) -> Lane {
        use Lane::*;
        use Op::*;
        match self {
            DecodeInt => Int,
            DecodeIntArray => IntArray,
            DecodeTextArray | DecodeItems | DecodeKeys | DecodeValues => TextArray,
            DecodeBool | IsNull => Bool,
            DecodeFloat => Float,
            DecodeDecimal => Decimal,
            Shape => Unit,
            DecodePrefix | DecodeIndex => DecodeError,
            EncodePrefix | EncodeIndex => EncodeError,
            _ => Text,
        }
    }
    pub fn failure(self) -> Option<i32> {
        use Op::*;
        match self {
            Validate | Shape | Field | DecodeString | DecodeInt | DecodeBool | DecodeFloat
            | DecodeDecimal | DecodeIntArray | DecodeTextArray | DecodeItems | DecodeKeys
            | DecodeValues => Some(DECODE),
            CheckEncoding | Concat | EncodeString | EncodeInt | EncodeBool | EncodeFloat
            | EncodeDecimal | EncodeIntArray | EncodeTextArray | EncodeItems | EncodeEntries => {
                Some(ENCODE)
            }
            DecodePrefix | EncodePrefix | DecodePath | EncodePath | DecodeIndex | EncodeIndex
            | IsNull => None,
        }
    }
}

pub fn class(tag: i32) -> i32 {
    if tag < 0 { tag & 255 } else { tag }
}

fn key_path(key: &str) -> String {
    if key.len() > 128 {
        return "[…]".to_owned();
    }
    if key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return format!(".{key}");
    }
    format!("[{}]", quote(key))
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\0'..='\u{1f}' => write!(out, "\\u{:04x}", ch as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Default)]
struct Object {
    fields: BTreeMap<String, Range<usize>>,
    keys: Vec<String>,
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    items: usize,
}
type Parse<T> = Result<T, String>;
fn wrong() -> String {
    String::new()
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            items: 0,
        }
    }
    fn peek(&self) -> Option<u8> {
        self.source.as_bytes().get(self.pos).copied()
    }
    fn take(&mut self, ch: u8) -> bool {
        let same = self.peek() == Some(ch);
        self.pos += usize::from(same);
        same
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\t' | b'\r')) {
            self.pos += 1;
        }
    }
    fn digits(&mut self) -> Parse<()> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        (self.pos > start).then_some(()).ok_or_else(wrong)
    }
    fn number(&mut self) -> Parse<()> {
        self.take(b'-');
        if !self.take(b'0') {
            self.digits()?;
        }
        if self.take(b'.') {
            self.digits()?;
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'-') {
                self.take(b'+');
            }
            self.digits()?;
        }
        Ok(())
    }
    fn code(&mut self) -> Parse<u32> {
        let mut value = 0;
        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|b| char::from(b).to_digit(16))
                .ok_or_else(wrong)?;
            self.pos += 1;
            value = value * 16 + digit;
        }
        Ok(value)
    }
    fn string(&mut self) -> Parse<String> {
        if !self.take(b'"') {
            return Err(wrong());
        }
        let mut value = String::new();
        loop {
            let start = self.pos;
            while matches!(self.peek(),Some(b) if b>=32 && b!=b'"'&&b!=b'\\') {
                self.pos += 1;
            }
            value.push_str(&self.source[start..self.pos]);
            if self.take(b'"') {
                return Ok(value);
            }
            if !self.take(b'\\') {
                return Err(wrong());
            }
            let escape = self.peek().ok_or_else(wrong)?;
            self.pos += 1;
            value.push(match escape {
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'"' | b'/' | b'\\' => char::from(escape),
                b'u' => {
                    let mut scalar = self.code()?;
                    if (0xd800..=0xdbff).contains(&scalar) {
                        if !self.take(b'\\') || !self.take(b'u') {
                            return Err(wrong());
                        }
                        let low = self.code()?;
                        if !(0xdc00..=0xdfff).contains(&low) {
                            return Err(wrong());
                        }
                        scalar = 0x10000 + ((scalar - 0xd800) << 10) + (low - 0xdc00);
                    }
                    char::from_u32(scalar).ok_or_else(wrong)?
                }
                _ => return Err(wrong()),
            });
        }
    }
    fn object(&mut self, depth: usize) -> Parse<Object> {
        let mut obj = Object::default();
        self.ws();
        if self.take(b'}') {
            return Ok(obj);
        }
        loop {
            let key = self.string()?;
            self.ws();
            if obj.fields.contains_key(&key) || !self.take(b':') {
                return Err(key_path(&key));
            }
            self.ws();
            let start = self.pos;
            self.value(depth + 1)
                .map_err(|suffix| key_path(&key) + &suffix)?;
            obj.fields.insert(key.clone(), start..self.pos);
            self.ws();
            if self.take(b'}') {
                obj.keys.push(key);
                return Ok(obj);
            }
            if !self.take(b',') {
                return Err(key_path(&key));
            }
            obj.keys.push(key);
            self.ws();
        }
    }
    fn array(&mut self, depth: usize, mut item: impl FnMut(&str) -> Parse<()>) -> Parse<()> {
        self.ws();
        if self.take(b']') {
            return Ok(());
        }
        let mut i = 0;
        loop {
            let start = self.pos;
            self.value(depth + 1)
                .and_then(|_| item(&self.source[start..self.pos]))
                .map_err(|suffix| format!("[{i}]{suffix}"))?;
            self.ws();
            if self.take(b']') {
                return Ok(());
            }
            if !self.take(b',') {
                return Err(format!("[{i}]"));
            }
            self.ws();
            i += 1;
        }
    }
    fn value(&mut self, depth: usize) -> Parse<Option<Object>> {
        self.items += 1;
        if depth > DEPTH || self.items > MAX_ITEMS {
            return Err(wrong());
        }
        if self.take(b'{') {
            return self.object(depth).map(Some);
        }
        if self.take(b'[') {
            self.array(depth, |_| Ok(()))?;
        } else if self.peek() == Some(b'"') {
            self.string()?;
        } else if matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
            self.number()?;
        } else {
            let keyword = ["true", "false", "null"]
                .into_iter()
                .find(|key| self.source[self.pos..].starts_with(key))
                .ok_or_else(wrong)?;
            self.pos += keyword.len();
        }
        Ok(None)
    }
    fn document(mut self) -> Parse<Option<Object>> {
        if self.source.len() > LIMIT {
            return Err(wrong());
        }
        self.ws();
        let value = self.value(0)?;
        self.ws();
        (self.pos == self.source.len())
            .then_some(value)
            .ok_or_else(wrong)
    }
}

/// Canonical positive tags identify the error type. Negative handles keep
/// immutable path identities alive while a Result is stored or propagated.
#[derive(Default)]
pub struct State {
    paths: Vec<String>,
    indices: BTreeMap<String, i32>,
    cached: Option<(String, Object)>,
    pub pending: Option<String>,
    // Array imports exchange values, never guest pointers to container layouts.
    decoded: std::collections::VecDeque<Reply>,
    encoded: String,
    count: usize,
    exceeded: bool,
}

#[derive(Default)]
pub struct Reply {
    pub lo: i64,
    pub hi: i64,
    pub text: Option<String>,
    pub status: i32,
}

impl Reply {
    fn scalar(lo: i64) -> Self {
        Self {
            lo,
            ..Self::default()
        }
    }
    fn text(text: String) -> Self {
        Self {
            lo: text.len() as i64,
            text: Some(text),
            ..Self::default()
        }
    }
}

impl State {
    fn suffix(&self, tag: i32) -> &str {
        if tag >= 0 {
            return "";
        }
        let slot = ((tag & i32::MAX) >> 8) as usize;
        self.paths.get(slot).map_or("[…]", String::as_str)
    }
    fn tag(&mut self, kind: i32, path: String) -> i32 {
        if path.is_empty() {
            return kind;
        }
        let i = if let Some(&i) = self.indices.get(&path) {
            i
        } else {
            let i = self.paths.len() as i32;
            if i < 0x7fffff {
                self.paths.push(path.clone());
                self.indices.insert(path, i);
            }
            i
        };
        i32::MIN | (i << 8) | kind
    }
    pub fn path(&self, tag: i32) -> String {
        format!("${}", self.suffix(tag))
    }
    pub fn describe(&self, tag: i32, name: &str) -> String {
        if matches!(class(tag), DECODE | ENCODE) {
            format!("{name} at {}", self.path(tag))
        } else {
            name.to_owned()
        }
    }
    fn object(&mut self, source: &str) -> Parse<&Object> {
        if self.cached.as_ref().is_none_or(|(s, _)| s != source) {
            let object = Parser::new(source).document()?.ok_or_else(wrong)?;
            self.cached = Some((source.to_owned(), object));
        }
        Ok(&self.cached.as_ref().unwrap().1)
    }
    pub fn invoke(&mut self, op: Op, lo: i64, hi: i64, x: &str, y: &str) -> Reply {
        match self.operation(op, lo, hi, x, y) {
            Ok(r) if r.text.as_ref().is_none_or(|t| t.len() <= LIMIT) => return r,
            Err(path) => {
                return Reply {
                    status: self.tag(op.failure().expect("fallible operation"), path),
                    ..Reply::default()
                };
            }
            _ => {}
        }
        Reply {
            status: op.failure().unwrap_or(ENCODE),
            ..Reply::default()
        }
    }

    pub fn next_element(&mut self) -> Option<Reply> {
        self.decoded.pop_front()
    }

    pub fn push_element(&mut self, n: i64, text: Option<&str>) {
        if self.exceeded {
            return;
        }
        let encoded = &mut self.encoded;
        if self.count > 0 {
            encoded.push(',');
        }
        self.count += 1;
        if self.count >= MAX_ITEMS || text.is_some_and(|s| s.len() > LIMIT) {
            self.exceeded = true;
            return;
        }
        if let Some(s) = text {
            // Text lanes carry either a String or a validated wire fragment.
            if n == 1 {
                encoded.push_str(s);
            } else {
                encoded.push_str(&quote(s));
            }
        } else {
            write!(encoded, "{n}").unwrap();
        }
        self.exceeded = encoded.len() > LIMIT - 2;
    }

    fn operation(&mut self, op: Op, lo: i64, hi: i64, x: &str, y: &str) -> Parse<Reply> {
        use Op::*;
        let x = if matches!(
            op,
            DecodeInt | DecodeFloat | DecodeDecimal | DecodeBool | DecodeString
        ) {
            x.trim_matches([' ', '\t', '\r', '\n'])
        } else {
            x
        };
        let text = Reply::text;
        let scalar = Reply::scalar;
        let number = || {
            let mut p = Parser::new(x);
            p.number()?;
            if p.pos != x.len() {
                return Err(wrong());
            }
            Ok(x)
        };
        Ok(match op {
            Validate | CheckEncoding => {
                let parsed = Parser::new(x).document()?;
                if let Some(obj) = parsed {
                    self.cached = Some((x.to_owned(), obj));
                }
                text(x.to_owned())
            }
            Shape => {
                let keys = y.split('|').collect::<std::collections::BTreeSet<_>>();
                let obj = self.object(x)?;
                if let Some(key) = obj.keys.iter().find(|k| !keys.contains(k.as_str())) {
                    return Err(key_path(key));
                }
                scalar(0)
            }
            Field => {
                let obj = self.object(x)?;
                text(obj.fields.get(y).map_or("", |r| &x[r.clone()]).to_owned())
            }
            Concat => {
                if x.len() + y.len() > LIMIT {
                    return Err(wrong());
                }
                text(x.to_owned() + y)
            }
            DecodeString => {
                let mut p = Parser::new(x);
                let value = p.string()?;
                if p.pos != x.len() {
                    return Err(wrong());
                }
                text(value)
            }
            DecodeBool => scalar(match x {
                "true" => 1,
                "false" => 0,
                _ => return Err(wrong()),
            }),
            DecodeInt | DecodeDecimal => {
                let token = number()?;
                let value = Decimal::parse(token.trim_start_matches('-'), token.starts_with('-'))
                    .map_err(|_| wrong())?;
                if op == DecodeInt {
                    scalar(value.to_int(false).map_err(|_| wrong())?)
                } else {
                    Reply {
                        lo: value.0 as i64,
                        hi: (value.0 >> 64) as i64,
                        ..Reply::default()
                    }
                }
            }
            DecodeFloat => {
                let n = number()?.parse::<f64>().map_err(|_| wrong())?;
                if !n.is_finite() {
                    return Err(wrong());
                }
                scalar(n.to_bits() as i64)
            }
            IsNull => scalar(i64::from(x.trim_matches([' ', '\t', '\r', '\n']) == "null")),
            DecodeKeys | DecodeValues => {
                let obj = self.object(x)?;
                self.decoded = obj
                    .keys
                    .iter()
                    .map(|key| {
                        text(if op == DecodeKeys {
                            key.clone()
                        } else {
                            x[obj.fields[key].clone()].to_owned()
                        })
                    })
                    .collect();
                scalar(self.decoded.len() as i64)
            }
            DecodeIntArray | DecodeTextArray | DecodeItems => {
                let mut p = Parser::new(x);
                p.ws();
                if x.len() > LIMIT || !p.take(b'[') {
                    return Err(wrong());
                }
                p.items = 1;
                let element = if op == DecodeIntArray {
                    DecodeInt
                } else {
                    DecodeString
                };
                let mut decoded = std::collections::VecDeque::new();
                p.array(0, |token| {
                    decoded.push_back(if op == DecodeItems {
                        text(token.to_owned())
                    } else {
                        self.operation(element, 0, 0, token, "")?
                    });
                    Ok(())
                })?;
                p.ws();
                if p.pos != x.len() {
                    return Err(wrong());
                }
                self.decoded = decoded;
                scalar(self.decoded.len() as i64)
            }
            EncodeIntArray | EncodeTextArray | EncodeItems | EncodeEntries => {
                let encoded = std::mem::take(&mut self.encoded);
                let count = std::mem::take(&mut self.count);
                if std::mem::take(&mut self.exceeded) || lo != count as i64 {
                    return Err(wrong());
                }
                text(if op == EncodeEntries {
                    format!("{{{encoded}}}")
                } else {
                    format!("[{encoded}]")
                })
            }
            EncodeInt => text(lo.to_string()),
            EncodeFloat => {
                let f = f64::from_bits(lo as u64);
                if !f.is_finite() {
                    return Err(wrong());
                }
                text(numbers::float_text(f))
            }
            EncodeDecimal => text(Decimal::unpack(lo, hi).ok_or_else(wrong)?.to_string()),
            EncodeBool => text((lo != 0).to_string()),
            EncodeString => text(quote(x)),
            DecodePath | EncodePath => text(self.path(lo as i32)),
            DecodeIndex | EncodeIndex => {
                let kind = if op == DecodeIndex { DECODE } else { ENCODE };
                let path = format!("[{hi}]{}", self.suffix(lo as i32));
                scalar(self.tag(kind, path).into())
            }
            DecodePrefix | EncodePrefix => {
                let kind = if op == DecodePrefix { DECODE } else { ENCODE };
                let path = key_path(x) + self.suffix(lo as i32);
                scalar(self.tag(kind, path).into())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn array_limits_include_the_root_and_reset_after_failure() {
        let mut state = State::default();
        for n in 0..MAX_ITEMS {
            state.push_element(n as i64, None);
        }
        assert_eq!(
            state
                .invoke(Op::EncodeIntArray, MAX_ITEMS as i64, 0, "", "")
                .status,
            ENCODE
        );
        let count = (MAX_ITEMS - 1) as i64;
        for n in 0..count {
            state.push_element(n, None);
        }
        let wire = state
            .invoke(Op::EncodeIntArray, count, 0, "", "")
            .text
            .unwrap();
        assert_eq!(state.invoke(Op::DecodeIntArray, 0, 0, &wire, "").lo, count);
        for n in 0..count {
            assert_eq!(state.next_element().unwrap().lo, n);
        }
        assert!(state.next_element().is_none());
        let overflow = wire.replacen(']', ",0]", 1);
        let error = state.invoke(Op::DecodeIntArray, 0, 0, &overflow, "").status;
        assert_eq!(state.path(error), format!("$[{count}]"));
        assert!(state.next_element().is_none());
    }

    #[test]
    fn strict_tokens_keep_source_ranges_and_decoded_keys() {
        let mut state = State::default();
        let wire = r#" {"n" : 9007199254740993, "s" : "\uD83D\uDC3C", "a": [4,true,null]} "#;
        assert_eq!(state.invoke(Op::Shape, 0, 0, wire, "n|s|a").status, 0);
        let n = state.invoke(Op::Field, 0, 0, wire, "n").text.unwrap();
        assert_eq!(
            state.invoke(Op::DecodeInt, 0, 0, &n, "").lo,
            9007199254740993
        );
        let s = state.invoke(Op::Field, 0, 0, wire, "s").text.unwrap();
        assert_eq!(
            state.invoke(Op::DecodeString, 0, 0, &s, "").text.as_deref(),
            Some("🐼")
        );
        let dup = state
            .invoke(Op::Validate, 0, 0, r#"{"a":[1,{"h":null,"\u0068":2}]}"#, "")
            .status;
        let bad = state
            .invoke(Op::Validate, 0, 0, r#"{"b":"\udc00"}"#, "")
            .status;
        assert_eq!(state.path(bad), "$.b");
        assert_eq!(state.path(dup), "$.a[1].h");
        assert_eq!(class(dup), DECODE);
        let more = state.invoke(Op::DecodePrefix, dup.into(), 0, "root", "").lo as i32;
        assert_eq!(state.path(more), "$.root.a[1].h");
        assert_eq!(state.path(dup), "$.a[1].h");
        for bad in [
            "+1",
            "-.0",
            "01",
            "1e",
            "true false",
            "[1,]",
            r#""\uDc00""#,
            r#""\uD800!\n""#,
            r#""\q""#,
            "[{}\n",
            r#"{"a":1,}"#,
            "[1e+.1]",
        ] {
            assert!(Parser::new(bad).document().is_err(), "{bad}");
        }
        assert!(
            Parser::new(&("[".repeat(70) + &"]".repeat(70)))
                .document()
                .is_err()
        );
        for &op in OPS {
            assert_eq!(op, OPS[op as usize - 1]);
            assert!(op.inputs().len() <= 2);
            assert!(!matches!(op.output(), Lane::Unit) || op == Op::Shape);
        }
    }
}
