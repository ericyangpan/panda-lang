//! The host codec handles wire syntax and scalar conversions. Panda code
//! selects fields, validates refinements and constructs values.
use crate::{decimal::Decimal, numbers};
use std::{borrow::Cow, collections::BTreeMap, fmt::Write, ops::Range};

pub const DECODE: i32 = 10;
pub const ENCODE: i32 = 11;
// Validate and CheckEncoding preserve the exact input bytes. New emitters
// keep that input live across the check. Older guests request a copy (0).
pub const KEEP_INPUT: i64 = 1;
pub(crate) const LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const MAX_ITEMS: usize = 65_536;
const DEPTH: usize = 64;
const HEX: &[u8; 16] = b"0123456789abcdef";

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
    pub fn preserves_input(self) -> bool {
        matches!(self, Self::Validate | Self::CheckEncoding)
    }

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
    format!("[{}]", quote(key).expect("bounded JSON path key"))
}

fn quote(s: &str) -> Parse<String> {
    if s.len() > LIMIT - 2 {
        return Err(wrong());
    }
    let mut out = String::with_capacity(s.len() + 2);
    quote_into(&mut out, s, LIMIT)
        .then_some(out)
        .ok_or_else(wrong)
}

// Both directions stop at a quote, a backslash or a control byte. These
// are all ASCII, so the returned offset in UTF-8 is always a boundary.
#[inline]
fn string_span(bytes: &[u8]) -> usize {
    if matches!(bytes.first(), None | Some(b'"' | b'\\' | 0..=31)) {
        return 0;
    }
    // One leading word and at least one full block are needed to
    // benefit from the wider scan.
    if bytes.len() < 40 {
        return string_word_span(bytes);
    }
    let first = string_word_span(&bytes[..8]);
    if first < 8 {
        return first;
    }
    long_string_span(bytes)
}

fn long_string_span(bytes: &[u8]) -> usize {
    // Bitwise OR lets the compiler test a block in parallel. Leave the
    // first matching block to the word scan to find the exact byte.
    let mut tail = &bytes[8..];
    while let Some((block, rest)) = tail.split_first_chunk::<32>() {
        let mut hit = false;
        for &byte in block {
            hit |= (byte < 32) | (byte == b'"') | (byte == b'\\');
        }
        if hit {
            break;
        }
        tail = rest;
    }
    bytes.len() - tail.len() + string_word_span(tail)
}

#[inline]
fn string_word_span(mut bytes: &[u8]) -> usize {
    let len = bytes.len();
    const ONES: u64 = u64::from_le_bytes([1; 8]);
    const HIGH: u64 = u64::from_le_bytes([0x80; 8]);
    while let Some((block, rest)) = bytes.split_first_chunk::<8>() {
        let raw = u64::from_le_bytes(*block);
        let quote = raw ^ u64::from_le_bytes([b'"'; 8]);
        let slash = raw ^ u64::from_le_bytes([b'\\'; 8]);
        // Subtracting a threshold sets the high bit for a smaller ASCII
        // byte. XOR reduces equality to a zero-byte test. A borrow can
        // mark later lanes too, so only use the first hit in byte order.
        let flags = (raw.wrapping_sub(32 * ONES) & !raw)
            | (quote.wrapping_sub(ONES) & !quote)
            | (slash.wrapping_sub(ONES) & !slash);
        let hits = flags & HIGH;
        if hits != 0 {
            return len - bytes.len() + hits.trailing_zeros() as usize / 8;
        }
        bytes = rest;
    }
    while let Some((&byte, rest)) = bytes.split_first() {
        if matches!(byte, b'"' | b'\\' | 0..=31) {
            break;
        }
        bytes = rest;
    }
    len - bytes.len()
}

// Reject expansion past the wire budget before allocating the oversized
// fragment. A failed destination is discarded by the caller.
#[inline]
fn quote_into(out: &mut String, s: &str, limit: usize) -> bool {
    let Some(spare) = limit.checked_sub(out.len() + s.len() + 2) else {
        return false;
    };
    let i = string_span(s.as_bytes());
    out.push('"');
    if i == s.len() {
        out.push_str(s);
        out.push('"');
        true
    } else {
        quote_escaped(out, s, i, spare)
    }
}

// The opening quote is already written. The budget includes every
// original byte and both quotes, so only escape expansion uses spare.
#[inline(never)]
fn quote_escaped(out: &mut String, s: &str, mut i: usize, mut spare: usize) -> bool {
    // JSON gives five control bytes a short spelling. All others use
    // a lowercase six-byte escape, including the leading backslash.
    const CONTROL: [&str; 32] = [
        "\\u0000", "\\u0001", "\\u0002", "\\u0003", "\\u0004", "\\u0005", "\\u0006", "\\u0007",
        "\\b", "\\t", "\\n", "\\u000b", "\\f", "\\r", "\\u000e", "\\u000f", "\\u0010", "\\u0011",
        "\\u0012", "\\u0013", "\\u0014", "\\u0015", "\\u0016", "\\u0017", "\\u0018", "\\u0019",
        "\\u001a", "\\u001b", "\\u001c", "\\u001d", "\\u001e", "\\u001f",
    ];
    let bytes = s.as_bytes();
    let mut start = 0;
    while let Some(&byte) = bytes.get(i) {
        let escape = match byte {
            b'\\' => "\\\\",
            b'"' => "\\\"",
            0..=31 => CONTROL[usize::from(byte)],
            _ => unreachable!("string span ended at an ordinary byte"),
        };
        let extra = escape.len() - 1;
        if spare < extra {
            return false;
        }
        spare -= extra;
        if i > start {
            out.push_str(&s[start..i]);
        }
        // Constant lengths let the compiler inline both small copies.
        if extra == 1 {
            out.push_str(&escape[..2]);
        } else {
            out.push_str(&escape[..6]);
        }
        start = i + 1;
        i = start + string_span(&bytes[start..]);
    }
    out.push_str(&s[start..]);
    out.push('"');
    true
}

// Keep source ranges for unescaped keys. The cache owns the exact input
// bytes, so field names and values can both refer to the same document.
enum Key {
    Plain(Range<usize>),
    Escaped(String),
}

impl Key {
    fn text<'a>(&'a self, source: &'a str) -> &'a str {
        match self {
            Key::Plain(range) => &source[range.clone()],
            Key::Escaped(text) => text,
        }
    }
}

#[derive(Default)]
struct Object {
    entries: Vec<(Key, Range<usize>)>,
    index: BTreeMap<String, usize>,
}

impl Object {
    fn get(&self, source: &str, name: &str) -> Option<&Range<usize>> {
        let slot = if self.index.is_empty() {
            self.entries
                .iter()
                .position(|(key, _)| key.text(source) == name)?
        } else {
            *self.index.get(name)?
        };
        Some(&self.entries[slot].1)
    }

    fn push(&mut self, source: &str, key: Key, value: Range<usize>) {
        // Small records need no second allocation. Large objects still have
        // bounded lookup costs for every duplicate check and field read.
        if self.entries.len() == 8 {
            for (i, (previous, _)) in self.entries.iter().enumerate() {
                self.index.insert(previous.text(source).to_owned(), i);
            }
        }
        if !self.index.is_empty() {
            self.index
                .insert(key.text(source).to_owned(), self.entries.len());
        }
        self.entries.push((key, value));
    }
}

pub(super) struct Parser<'a> {
    source: &'a str,
    pos: usize,
    items: usize,
}
type Parse<T> = Result<T, String>;
fn wrong() -> String {
    String::new()
}

fn decimal_token(token: &str) -> Parse<Decimal> {
    let digits = token.trim_start_matches('-');
    // The JSON grammar has already been checked. Zero is exact even when
    // the exponent itself is too large for Decimal's literal parser.
    Decimal::parse(digits, token.starts_with('-')).or_else(|_| {
        if digits
            .trim_start_matches(['0', '.'])
            .starts_with(['e', 'E'])
        {
            Ok(Decimal::from_int(0))
        } else {
            Err(wrong())
        }
    })
}

fn integer_token(token: &str) -> Parse<i64> {
    if token.contains(['.', 'e', 'E']) {
        decimal_token(token)?.to_int(false).map_err(|_| wrong())
    } else {
        token.parse::<i64>().map_err(|_| wrong())
    }
}

// Every binary64 rounding midpoint has at most 768 significant decimal
// digits. For negative powers of two its coefficient is below 2^54 * 5^1075
// (< 10^768), and positive powers need at most 309 digits.
const MIDPOINT_DIGITS: usize = 768;

fn compact_float(token: &str) -> String {
    // Some float parsers bound the exponent before accounting for the
    // mantissa length. Combine them first. An exponent outside i32 cannot
    // be cancelled by the digits of a document limited to 16 MiB.
    let (base, exp) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let power = exp.parse::<i32>().unwrap_or(if exp.starts_with('-') {
        i32::MIN
    } else {
        i32::MAX
    });
    let fraction = base.split_once('.').map_or(0, |(_, tail)| tail.len());
    let mut exponent = i64::from(power) - fraction as i64;
    let mut digits = base
        .bytes()
        .filter(u8::is_ascii_digit)
        .skip_while(|&d| d == b'0');
    let mut text = String::with_capacity(MIDPOINT_DIGITS + 16);
    if base.starts_with('-') {
        text.push('-');
    }
    text.extend(digits.by_ref().take(MIDPOINT_DIGITS).map(char::from));
    if text.is_empty() || text == "-" {
        text.push('0');
        return text;
    }
    // Beyond the last possible midpoint digit, one nonzero digit preserves
    // which side of every tie the original token lies on.
    let mut nonzero = false;
    for digit in digits {
        exponent += 1;
        nonzero |= digit != b'0';
    }
    if nonzero {
        text.push('1');
        exponent -= 1;
    }
    write!(text, "e{exponent}").unwrap();
    text
}

fn float_token(token: &str) -> Parse<f64> {
    let value = if token.len() <= MIDPOINT_DIGITS {
        token.parse::<f64>()
    } else {
        compact_float(token).parse()
    }
    .map_err(|_| wrong())?;
    value.is_finite().then_some(value).ok_or_else(wrong)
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
    fn number(&mut self) -> Parse<&'a str> {
        let start = self.pos;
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
        Ok(&self.source[start..self.pos])
    }
    // Accumulate up to 18 digits in one pass. Longer tokens and decimal
    // notation use the exact conversion, including the asymmetric i64::MIN.
    fn integer(&mut self) -> Parse<i64> {
        let start = self.pos;
        let negative = self.take(b'-');
        let Some(first @ b'0'..=b'9') = self.peek() else {
            return Err(wrong());
        };
        self.pos += 1;
        let mut value = i64::from(first - b'0');
        if value != 0 {
            while let Some(digit @ b'0'..=b'9') = self.peek() {
                if value >= 100_000_000_000_000_000 {
                    break;
                }
                value = value * 10 + i64::from(digit - b'0');
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'0'..=b'9' | b'.' | b'e' | b'E')) {
            self.pos = start;
            return integer_token(self.number()?);
        }
        Ok(if negative { -value } else { value })
    }
    fn code(&mut self) -> Parse<u32> {
        // A JSON Unicode escape has exactly four ASCII hex digits. Check
        // the entire code unit before advancing past any part of it.
        const DIGITS: [u8; 256] = {
            let mut values = [u8::MAX; 256];
            let mut i = 0;
            while i < HEX.len() {
                values[HEX[i] as usize] = i as u8;
                values[HEX[i].to_ascii_uppercase() as usize] = i as u8;
                i += 1;
            }
            values
        };
        let digits = self.source.as_bytes()[self.pos..]
            .first_chunk::<4>()
            .ok_or_else(wrong)?;
        let mut value = 0;
        for &byte in digits {
            let digit = DIGITS[usize::from(byte)];
            if digit == u8::MAX {
                return Err(wrong());
            }
            value = value * 16 + u32::from(digit);
        }
        self.pos += 4;
        Ok(value)
    }
    #[inline(always)]
    fn string_run(&mut self) -> &'a str {
        let start = self.pos;
        self.pos += string_span(&self.source.as_bytes()[start..]);
        &self.source[start..self.pos]
    }
    #[inline(always)]
    fn string(&mut self) -> Parse<Cow<'a, str>> {
        if !self.take(b'"') {
            return Err(wrong());
        }
        let first = self.string_run();
        if self.take(b'"') {
            return Ok(Cow::Borrowed(first));
        }
        self.escaped_string(first).map(Cow::Owned)
    }
    fn escaped_string(&mut self, first: &str) -> Parse<String> {
        let mut value = String::with_capacity(first.len() + 16);
        value.push_str(first);
        loop {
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
            if self.peek() == Some(b'\\') {
                continue;
            }
            value.push_str(self.string_run());
            if self.take(b'"') {
                return Ok(value);
            }
        }
    }
    fn object(&mut self, depth: usize) -> Parse<Object> {
        let mut obj = Object::default();
        self.ws();
        if self.take(b'}') {
            return Ok(obj);
        }
        loop {
            let name_start = self.pos + 1;
            let key = self.string()?;
            self.ws();
            if obj.get(self.source, &key).is_some() || !self.take(b':') {
                return Err(key_path(&key));
            }
            self.ws();
            let start = self.pos;
            self.value(depth + 1)
                .map_err(|suffix| key_path(&key) + &suffix)?;
            let end = self.pos;
            self.ws();
            let last = self.take(b'}');
            if !last && !self.take(b',') {
                return Err(key_path(&key));
            }
            let key = match key {
                Cow::Borrowed(s) => Key::Plain(name_start..name_start + s.len()),
                Cow::Owned(s) => Key::Escaped(s),
            };
            obj.push(self.source, key, start..end);
            if last {
                return Ok(obj);
            }
            self.ws();
        }
    }
    fn array(
        &mut self,
        depth: usize,
        mut item: impl FnMut(Range<usize>) -> Parse<()>,
    ) -> Parse<()> {
        self.ws();
        if self.take(b']') {
            return Ok(());
        }
        let mut i = 0;
        loop {
            let start = self.pos;
            self.value(depth + 1)
                .and_then(|_| item(start..self.pos))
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
    fn array_document(mut self, item: impl FnMut(Range<usize>) -> Parse<()>) -> Parse<()> {
        self.ws();
        if self.source.len() > LIMIT || !self.take(b'[') {
            return Err(wrong());
        }
        self.items = 1;
        self.array(0, item)?;
        self.ws();
        (self.pos == self.source.len())
            .then_some(())
            .ok_or_else(wrong)
    }
    fn enter(&mut self, depth: usize) -> Parse<()> {
        self.items += 1;
        if depth > DEPTH || self.items > MAX_ITEMS {
            return Err(wrong());
        }
        Ok(())
    }
    fn value(&mut self, depth: usize) -> Parse<Option<Object>> {
        self.enter(depth)?;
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

// Index only the top-level container. Exact input equality is required to
// reuse offsets across host calls, even for two strings of the same length.
enum Cached {
    Object(String, Object),
    Array(String, Vec<Range<usize>>),
}

/// Canonical positive tags identify the error type. Negative handles keep
/// immutable path identities alive while a Result is stored or propagated.
#[derive(Default)]
pub struct State {
    paths: Vec<String>,
    indices: BTreeMap<String, i32>,
    cached: Option<Cached>,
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
        if !matches!(&self.cached, Some(Cached::Object(s, _)) if s == source) {
            let object = Parser::new(source).document()?.ok_or_else(wrong)?;
            self.cached = Some(Cached::Object(source.to_owned(), object));
        }
        match &self.cached {
            Some(Cached::Object(_, obj)) => Ok(obj),
            _ => unreachable!(),
        }
    }
    fn validate(&mut self, source: &str) -> Parse<()> {
        let mut parser = Parser::new(source);
        parser.ws();
        if parser.peek() == Some(b'[') {
            let mut ranges = Vec::new();
            parser.array_document(|range| {
                ranges.push(range);
                Ok(())
            })?;
            self.cached = Some(Cached::Array(source.to_owned(), ranges));
        } else if let Some(obj) = parser.document()? {
            self.cached = Some(Cached::Object(source.to_owned(), obj));
        }
        Ok(())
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
        // Reserve the first byte for the delimiter before writing fragments.
        // The final operation tells us whether these are entries or items.
        encoded.push(if self.count == 0 { '[' } else { ',' });
        self.count += 1;
        if self.count >= MAX_ITEMS {
            self.exceeded = true;
            return;
        }
        if let Some(s) = text {
            if n == 1 {
                if s.len() > (LIMIT - 1).saturating_sub(encoded.len()) {
                    self.exceeded = true;
                    return;
                }
                encoded.push_str(s);
            } else if !quote_into(encoded, s, LIMIT - 1) {
                self.exceeded = true;
                return;
            }
        } else {
            write!(encoded, "{n}").unwrap();
        }
        self.exceeded = encoded.len() > LIMIT - 1;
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
                if op == Validate {
                    self.validate(x)?;
                } else {
                    Parser::new(x).document()?;
                }
                if lo == KEEP_INPUT {
                    scalar(0)
                } else {
                    text(x.to_owned())
                }
            }
            Shape => {
                let obj = self.object(x)?;
                let index = (y.len() > 128)
                    .then(|| y.split('|').collect::<std::collections::BTreeSet<_>>());
                for (key, _) in &obj.entries {
                    let field = key.text(x);
                    let allowed = match &index {
                        Some(names) => names.contains(field),
                        None => !y.is_empty() && y.split('|').any(|name| name == field),
                    };
                    if !allowed {
                        return Err(key_path(field));
                    }
                }
                scalar(0)
            }
            Field => {
                let obj = self.object(x)?;
                text(obj.get(x, y).map_or("", |r| &x[r.clone()]).to_owned())
            }
            Concat => {
                if x.len() + y.len() > LIMIT {
                    return Err(wrong());
                }
                let mut result = String::with_capacity(x.len() + y.len());
                result.push_str(x);
                result.push_str(y);
                text(result)
            }
            DecodeString => {
                let mut p = Parser::new(x);
                let value = p.string()?;
                if p.pos != x.len() {
                    return Err(wrong());
                }
                text(value.into_owned())
            }
            DecodeBool => scalar(match x {
                "true" => 1,
                "false" => 0,
                _ => return Err(wrong()),
            }),
            DecodeInt => {
                let mut p = Parser::new(x);
                let value = p.integer()?;
                if p.pos != x.len() {
                    return Err(wrong());
                }
                scalar(value)
            }
            DecodeFloat => scalar(float_token(number()?)?.to_bits() as i64),
            DecodeDecimal => {
                let value = decimal_token(number()?)?;
                Reply {
                    lo: value.0 as i64,
                    hi: (value.0 >> 64) as i64,
                    ..Reply::default()
                }
            }
            IsNull => scalar(i64::from(x.trim_matches([' ', '\t', '\r', '\n']) == "null")),
            DecodeKeys | DecodeValues => {
                let obj = self.object(x)?;
                self.decoded = obj
                    .entries
                    .iter()
                    .map(|(key, range)| {
                        text(if op == DecodeKeys {
                            key.text(x).to_owned()
                        } else {
                            x[range.clone()].to_owned()
                        })
                    })
                    .collect();
                scalar(self.decoded.len() as i64)
            }
            DecodeIntArray | DecodeTextArray | DecodeItems => {
                let ranges = match self.cached.take() {
                    Some(Cached::Array(source, ranges)) if source == x => Some(ranges),
                    _ => None,
                };
                let element = if op == DecodeIntArray {
                    DecodeInt
                } else {
                    DecodeString
                };
                let mut decoded =
                    std::collections::VecDeque::with_capacity(ranges.as_ref().map_or(0, Vec::len));
                let mut decode = |range: Range<usize>| -> Parse<()> {
                    let token = &x[range];
                    decoded.push_back(if op == DecodeItems {
                        text(token.to_owned())
                    } else {
                        self.operation(element, 0, 0, token, "")?
                    });
                    Ok(())
                };
                if let Some(ranges) = ranges {
                    for (i, range) in ranges.into_iter().enumerate() {
                        decode(range).map_err(|suffix| format!("[{i}]{suffix}"))?;
                    }
                } else {
                    Parser::new(x).array_document(decode)?;
                }
                self.decoded = decoded;
                scalar(self.decoded.len() as i64)
            }
            EncodeIntArray | EncodeTextArray | EncodeItems | EncodeEntries => {
                let mut encoded = std::mem::take(&mut self.encoded);
                let count = std::mem::take(&mut self.count);
                if std::mem::take(&mut self.exceeded) || lo != count as i64 {
                    return Err(wrong());
                }
                if count == 0 {
                    encoded.push('[');
                }
                if op == EncodeEntries {
                    encoded.replace_range(..1, "{");
                    encoded.push('}');
                } else {
                    encoded.push(']');
                }
                text(encoded)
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
            EncodeString => text(quote(x)?),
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
    fn array_indices_are_exact_scoped_and_preserve_token_error_paths() {
        let mut state = State::default();
        let wire = r#" [ 123, "🐼", [0, 2] ] "#;
        for cached in [true, false] {
            if cached {
                state.validate(wire).unwrap();
                assert!(matches!(state.cached, Some(Cached::Array(_, _))));
            }
            let failure = state.invoke(Op::DecodeIntArray, 0, 0, wire, "");
            assert_eq!(state.path(failure.status), "$[1]");
            assert!(state.cached.is_none());
            assert!(state.next_element().is_none());
            if cached {
                state.validate(wire).unwrap();
            }
            assert_eq!(state.invoke(Op::DecodeItems, 0, 0, wire, "").lo, 3);
            for token in ["123", r#""🐼""#, "[0, 2]"] {
                assert_eq!(state.next_element().unwrap().text.as_deref(), Some(token));
            }
            assert!(state.next_element().is_none());
        }
        state.validate("[10,1]").unwrap();
        assert_eq!(state.invoke(Op::DecodeIntArray, 0, 0, "[1,10]", "").lo, 2);
        assert_eq!(state.next_element().unwrap().lo, 1);
        assert_eq!(state.next_element().unwrap().lo, 10);
        for bad in ["[0] 1", "[0,]", r#"[{"a":1,"a":2}]"#] {
            let err = state.invoke(Op::Validate, KEEP_INPUT, 0, bad, "");
            assert_eq!(class(err.status), DECODE);
            assert!(state.cached.is_none());
        }
    }

    #[test]
    fn validation_can_return_the_original_text_without_copying_it() {
        let mut state = State::default();
        for op in [Op::Validate, Op::CheckEncoding] {
            let wire = r#"  {"name":"🐼\n","count":2} "#;
            let copied = state.invoke(op, 0, 0, wire, "");
            assert_eq!(copied.text.as_deref(), Some(wire));
            let retained = state.invoke(op, KEEP_INPUT, 0, wire, "");
            assert!(retained.status == 0 && retained.text.is_none());
            for mode in [KEEP_INPUT, 0] {
                let bad = state.invoke(op, mode, 0, r#"{"a":[0,1,]}"#, "");
                assert_eq!(class(bad.status), op.failure().unwrap());
                assert_eq!(state.path(bad.status), "$.a[2]");
                assert!(bad.text.is_none());
            }
        }
    }

    #[test]
    fn object_index_preserves_key_order_escapes_and_duplicate_detection() {
        let mut state = State::default();
        for width in [0, 1, 6, 7, 8, 9, 64, 1024] {
            let mut keys = vec!["🐼".to_string(), "a\nb".to_string(), "".to_string()];
            keys.extend((0..width).map(|i| format!("field{i}")));
            let wire = format!(
                "{{{}}}",
                keys.iter()
                    .enumerate()
                    .map(|(i, key)| format!("{}:{i}", quote(key).unwrap()))
                    .collect::<Vec<_>>()
                    .join(",")
            );
            let encoded = wire.replace('🐼', r"\ud83d\udc3c");
            for body in [&wire, &encoded] {
                assert_eq!(state.invoke(Op::Validate, 0, 0, body, "").status, 0);
                assert_eq!(
                    state.invoke(Op::Shape, 0, 0, body, &keys.join("|")).status,
                    0
                );
                let items = state.invoke(Op::DecodeKeys, 0, 0, body, "");
                assert_eq!(items.lo, keys.len() as i64);
                for (i, key) in keys.iter().enumerate() {
                    assert_eq!(state.next_element().unwrap().text.as_ref(), Some(key));
                    assert_eq!(
                        state.invoke(Op::Field, 0, 0, body, key).text,
                        Some(i.to_string())
                    );
                }
                let duplicate = format!("{},\"🐼\":0}}", &body[..body.len() - 1]);
                let status = state.invoke(Op::Validate, 0, 0, &duplicate, "").status;
                assert_eq!(state.path(status), "$[\"🐼\"]");
            }
        }
    }

    #[test]
    fn integer_scan_matches_document_grammar_and_exact_conversion() {
        for start in [
            "",
            "-",
            "0",
            "-0",
            "00",
            "01",
            "-01",
            "1",
            "-1",
            "9",
            "99999999999999999",
            "100000000000000000",
            "-999999999999999999",
            "1000000000000000000",
            "-9223372036854775808",
            "9223372036854775808",
            "92233720368547758070",
        ] {
            for end in [
                "", "0", "1", ".", ".0", ".5", "e", "e-1", "E+0", "e1000", "元",
            ] {
                let token = format!("{start}{end},");
                let mut plain = Parser::new(&token);
                let expected = plain.number().and_then(integer_token);
                let mut fast = Parser::new(&token);
                let result = fast.integer();
                assert_eq!(result, expected, "{token}");
                if result.is_ok() {
                    assert_eq!(fast.pos, plain.pos, "{token}");
                }
            }
        }
    }

    #[test]
    fn exact_zero_accepts_any_well_formed_exponent() {
        let mut state = State::default();
        for op in [Op::DecodeInt, Op::DecodeDecimal] {
            for input in [
                "0e2147483648",
                "-0.00E-2147483649",
                "0e+9999999999999999999999",
            ] {
                let reply = state.invoke(op, 0, 0, input, "");
                assert_eq!((reply.status, reply.lo, reply.hi), (0, 0, 0), "{input}");
            }
            for input in [
                "0e",
                "-0.0e+",
                "00e1",
                "0.e4",
                "1e2147483648",
                "-0.01e-2147483649",
            ] {
                assert_eq!(state.invoke(op, 0, 0, input, "").status, DECODE, "{input}");
            }
        }
    }

    #[test]
    fn a_distant_nonzero_digit_breaks_a_768_digit_tie() {
        // The two largest subnormals sum exactly. Divide their exact decimal
        // sum by two in decimal so the midpoint cannot round prematurely.
        let high = f64::from_bits(f64::MIN_POSITIVE.to_bits() - 1);
        let low = f64::from_bits(high.to_bits() - 1);
        let sum = format!("{:.1074}0", low + high);
        let mut half = String::from("0.");
        let mut carry = 0;
        for digit in sum[2..].bytes() {
            let n = carry * 10 + (digit - b'0');
            half.push(char::from(b'0' + n / 2));
            carry = n % 2;
        }
        assert_eq!(half.trim_start_matches(['0', '.']).len(), 768);
        assert_eq!(float_token(&half), Ok(low));
        half.push_str(&"0".repeat(1000));
        half.push('1');
        assert_eq!(float_token(&half), Ok(high));
    }

    #[test]
    fn long_float_mantissas_keep_binary64_limits_and_signed_zero() {
        let tail = "0".repeat(1024);
        for (base, power, expected) in [
            ("2.4703282292062327", "-324", Some(0.0)),
            ("2.4703282292062328", "-324", Some(f64::from_bits(1))),
            ("1.7976931348623157", "308", Some(f64::MAX)),
            ("1.7976931348623159", "308", None),
            ("-0.0", "2147483648", Some(-0.0)),
            ("-1.0", "-2147483649", Some(-0.0)),
            ("1.0", "2147483648", None),
        ] {
            let token = format!("{base}{tail}e{power}");
            assert_eq!(
                float_token(&token).ok().map(f64::to_bits),
                expected.map(f64::to_bits),
                "{base}e{power}"
            );
        }
    }

    #[test]
    fn exact_int_tokens_and_decimal_forms_agree_at_the_boundaries() {
        let mut state = State::default();
        for value in [i64::MIN, -1, 0, 1, 9007199254740993, i64::MAX] {
            for suffix in ["", ".0", "e0", "0e-1"] {
                if value == 0 && suffix == "0e-1" {
                    continue;
                }
                let reply = state.invoke(Op::DecodeInt, 0, 0, &format!("{value}{suffix}"), "");
                assert_eq!((reply.status, reply.lo), (0, value));
            }
        }
        for input in [
            "1.5",
            "01",
            "+1",
            "1e-1",
            "9223372036854775808",
            "-9223372036854775809",
        ] {
            assert_eq!(
                state.invoke(Op::DecodeInt, 0, 0, input, "").status,
                DECODE,
                "{input}"
            );
        }
    }

    #[test]
    fn string_spans_stop_at_the_first_special_byte_in_any_lane() {
        let check = |bytes: &[u8]| {
            let expected = bytes
                .iter()
                .position(|&b| b < 32 || b == b'"' || b == b'\\')
                .unwrap_or(bytes.len());
            assert_eq!(string_span(bytes), expected, "{bytes:?}");
        };
        // A borrow can cross to the next byte. Exercise every adjacent
        // pair both inside a word and at a word boundary.
        for a in 0..=255 {
            for b in 0..=255 {
                let mut data = [0x80; 16];
                for i in [5, 7] {
                    data[i] = a;
                    data[i + 1] = b;
                    check(&data);
                    data[i..=i + 1].fill(0x80);
                }
            }
        }
        // Include the first complete 32-byte block after the initial
        // word, the next block, and tails on either side of each.
        for len in (0..=24).chain([39, 40, 41, 71, 72, 73, 105]) {
            let mut data = vec![b'x'; len];
            check(&data);
            for i in 0..len {
                for byte in 0..=255 {
                    data[i] = byte;
                    check(&data);
                }
                data[i] = b'x';
            }
        }
    }

    #[test]
    fn unicode_escape_units_accept_exactly_four_hex_digits() {
        for code in 0..=u16::MAX {
            for digits in [format!("{code:04x}"), format!("{code:04X}")] {
                assert_eq!(Parser::new(&digits).code().unwrap(), u32::from(code));
            }
        }
        for bad in ["", "f", "00", "abc", "g000", "0G00", "00_0", "000 ", "🐼"] {
            assert!(Parser::new(bad).code().is_err(), "{bad:?}");
        }
        for wire in [
            r#""\uD800""#,
            r#""\uDC00""#,
            r#""\ud800\ud800""#,
            r#""\u0000\u00FF\udfff""#,
        ] {
            assert!(Parser::new(wire).string().is_err(), "{wire}");
        }
        let pairs = r#""\uD800\uDC00\uDBff\udfFF\u0000\\\t""#;
        assert_eq!(
            Parser::new(pairs).string().unwrap(),
            "\u{10000}\u{10ffff}\0\\\t"
        );
    }

    #[test]
    fn adjacent_escapes_preserve_utf8_and_the_exact_budget() {
        for ch in ('\0'..='\u{1f}').chain(['"', '\\']) {
            for n in [0, 1, 7, 8, 9, 39, 40, 41, 72] {
                let gap = "x".repeat(n);
                let text = format!("{gap}{ch}{ch}é{ch}{gap}{ch}🐼{ch}");
                let expected = serde_json::to_string(&text).unwrap();
                let limit = expected.len() + 1;
                let mut out = String::from("[");
                assert!(quote_into(&mut out, &text, limit));
                assert_eq!(&out[1..], expected);
                assert_eq!(Parser::new(&out[1..]).string().unwrap(), text);
                out.truncate(1);
                assert!(!quote_into(&mut out, &text, limit - 1));
                assert!(out.len() < limit);
            }
        }
    }

    #[test]
    fn string_escaping_counts_utf8_and_respects_remaining_wire_space() {
        let mut sample = String::from("🐼\"é\\");
        sample.extend((0..=31).map(char::from));
        sample.push_str("字幕");
        let expected = serde_json::to_string(&sample).unwrap();
        for prefix in ["", "[", r#"["hello","#] {
            let size = prefix.len() + expected.len();
            let mut exact = prefix.to_owned();
            assert!(quote_into(&mut exact, &sample, size));
            assert_eq!(exact, format!("{prefix}{expected}"));
            let mut short = prefix.to_owned();
            assert!(!quote_into(&mut short, &sample, size - 1));
            assert!(short.len() < size);
        }
        let mut state = State::default();
        for (op, empty) in [(Op::EncodeEntries, "{}"), (Op::EncodeTextArray, "[]")] {
            assert_eq!(state.invoke(op, 0, 0, "", "").text.as_deref(), Some(empty));
        }
        state.push_element(1, Some(r#""a":1"#));
        state.push_element(1, Some(r#""b":true"#));
        assert_eq!(
            state
                .invoke(Op::EncodeEntries, 2, 0, "", "")
                .text
                .as_deref(),
            Some(r#"{"a":1,"b":true}"#)
        );
    }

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
