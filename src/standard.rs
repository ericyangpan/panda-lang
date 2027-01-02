//! The standard operations shared by the compiler, embedded runtime and
//! standalone executables. Each operation has a distinct Wasm import.
//! Pure operations never consult process state.
use crate::{Grants, INPUT_LIMIT};

pub const TEXT_ERROR: i32 = 12;
pub const ENV_ERROR: i32 = 13;
pub const CLOCK_ERROR: i32 = 14;
pub const PATH_ERROR: i32 = 15;
pub const NATIVE_ERROR: i32 = 16;
pub const HTTP_ERROR: i32 = 17;
const FILE_ERROR: i32 = 8;
const LIMIT: usize = 65_535;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Text,
    Bytes,
    Strings,
    Int,
    Float,
    Decimal,
    Bool,
    Unit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Label {
    pub name: &'static str,
    pub required: bool,
}

pub struct Contract {
    pub name: &'static str,
    pub inputs: &'static [(Lane, Label)],
    pub output: Lane,
    pub failure: Option<i32>,
    pub effect: Option<&'static str>,
}

macro_rules! standard {
    ($( $op:ident => $name:literal, [$( $arg:ident $mode:tt $label:literal ),*], $result:ident, $error:expr, $effect:expr; )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
        pub enum Op { $( $op, )* }
        pub const OPS: &[Op] = &[$( Op::$op, )*];

        pub fn is_host_function(name: &str) -> bool {
            matches!(name, $($name)|*)
        }

        impl Op {
            pub fn contract(self) -> Contract {
                match self {
                    $( Self::$op => Contract {
                        name: $name,
                        inputs: &[$( (Lane::$arg, standard!(@label $mode $label)), )*],
                        output: Lane::$result,
                        failure: $error,
                        effect: $effect,
                    }, )*
                }
            }
        }
    };
    (@label : $label:literal) => { Label { name: $label, required: false } };
    (@label => $label:literal) => { Label { name: $label, required: true } };
}

standard! {
    Args => "std.env.args", [], Strings, None, Some("Arguments");
    Env => "std.env.value", [Text: "key"], Text, Some(ENV_ERROR), Some("Environment");
    Millis => "std.time.unix_millis", [], Int, Some(CLOCK_ERROR), Some("Clock");
    Utc => "std.time.utc", [Int: "millis"], Text, Some(CLOCK_ERROR), None;
    ParseUtc => "std.time.parse_utc", [Text: "text"], Int, Some(CLOCK_ERROR), None;
    FileSize => "std.fs.size", [Text: "path"], Int, Some(FILE_ERROR), Some("FileSystem.Read");
    List => "std.fs.list", [Text: "path"], Strings, Some(FILE_ERROR), Some("FileSystem.Read");
    Trim => "std.text.trim", [Text: "text"], Text, None, None;
    TrimStart => "std.text.trim_start", [Text: "text"], Text, None, None;
    TrimEnd => "std.text.trim_end", [Text: "text"], Text, None, None;
    Blank => "std.text.blank?", [Text: "text"], Bool, None, None;
    Ascii => "std.text.ascii?", [Text: "text"], Bool, None, None;
    Lines => "std.text.lines", [Text: "text"], Strings, Some(TEXT_ERROR), None;
    Split => "std.text.split", [Text: "text", Text => "by"], Strings, Some(TEXT_ERROR), None;
    Join => "std.text.join", [Strings: "items", Text => "with"], Text, Some(TEXT_ERROR), None;
    Concat => "std.text.concat", [Text: "left", Text: "right"], Text, Some(TEXT_ERROR), None;
    Replace => "std.text.replace", [Text: "text", Text: "pattern", Text => "with"], Text, Some(TEXT_ERROR), None;
    ReplaceFirst => "std.text.replace_first", [Text: "text", Text: "pattern", Text => "with"], Text, Some(TEXT_ERROR), None;
    ReplaceLast => "std.text.replace_last", [Text: "text", Text: "pattern", Text => "with"], Text, Some(TEXT_ERROR), None;
    Count => "std.text.count", [Text: "text", Text: "pattern"], Int, Some(TEXT_ERROR), None;
    Repeat => "std.text.repeat", [Text: "text", Int => "times"], Text, Some(TEXT_ERROR), None;
    Starts => "std.text.starts_with?", [Text: "text", Text: "prefix"], Bool, None, None;
    Ends => "std.text.ends_with?", [Text: "text", Text: "suffix"], Bool, None, None;
    RemovePrefix => "std.text.remove_prefix", [Text: "text", Text: "prefix"], Text, None, None;
    RemoveSuffix => "std.text.remove_suffix", [Text: "text", Text: "suffix"], Text, None, None;
    Lower => "std.text.lower_ascii", [Text: "text"], Text, None, None;
    Upper => "std.text.upper_ascii", [Text: "text"], Text, None, None;
    Compare => "std.text.compare", [Text: "left", Text: "right"], Int, None, None;
    Parse => "std.text.parse_int", [Text: "text"], Int, Some(TEXT_ERROR), None;
    ParseRadix => "std.text.parse_int_radix", [Text: "text", Int => "base"], Int, Some(TEXT_ERROR), None;
    FromUtf8 => "std.text.from_utf8", [Bytes: "bytes"], Text, Some(TEXT_ERROR), None;
    IntText => "std.text.from_int", [Int: "value"], Text, None, None;
    IntTextRadix => "std.text.from_int_radix", [Int: "value", Int => "base"], Text, Some(TEXT_ERROR), None;
    FloatText => "std.text.from_float", [Float: "value"], Text, None, None;
    DecimalText => "std.text.from_decimal", [Decimal: "value"], Text, None, None;
    PathName => "std.path.name", [Text: "path"], Text, None, None;
    Parent => "std.path.parent", [Text: "path"], Text, None, None;
    Stem => "std.path.stem", [Text: "path"], Text, None, None;
    Extension => "std.path.extension", [Text: "path"], Text, None, None;
    WithName => "std.path.with_name", [Text: "path", Text: "name"], Text, Some(PATH_ERROR), None;
    WithStem => "std.path.with_stem", [Text: "path", Text: "stem"], Text, Some(PATH_ERROR), None;
    WithExtension => "std.path.with_extension", [Text: "path", Text: "extension"], Text, Some(PATH_ERROR), None;
    PathJoin => "std.path.join", [Text: "base", Text: "part"], Text, Some(PATH_ERROR), None;
    PathAbsolute => "std.path.absolute?", [Text: "path"], Bool, None, None;
    PathNormalize => "std.path.normalize", [Text: "path"], Text, Some(PATH_ERROR), None;
    HttpMethod => "std.http.method", [], Text, Some(HTTP_ERROR), Some("Http");
    HttpTarget => "std.http.target", [], Text, Some(HTTP_ERROR), Some("Http");
    HttpBody => "std.http.body", [], Text, Some(HTTP_ERROR), Some("Http");
    HttpRespond => "std.http.respond", [Int => "status", Text => "body", Text => "content_type"], Unit, Some(HTTP_ERROR), Some("Http");
    NativeInt => "std.ffi.int", [Text: "library", Text: "operation", Strings: "arguments"], Int, Some(NATIVE_ERROR), Some("Native");
    NativeText => "std.ffi.string", [Text: "library", Text: "operation", Strings: "arguments"], Text, Some(NATIVE_ERROR), Some("Native");
    Sqrt => "std.math.sqrt", [Float: "value"], Float, Some(7), None;
    ParseDecimal => "std.text.parse_decimal", [Text: "text"], Decimal, Some(TEXT_ERROR), None;
    ParseFloat => "std.text.parse_float", [Text: "text"], Float, Some(TEXT_ERROR), None;
}

impl Op {
    pub fn uses_memory(self) -> bool {
        let c = self.contract();
        let dynamic = |lane| matches!(lane, Lane::Text | Lane::Bytes | Lane::Strings);
        dynamic(c.output) || c.inputs.iter().any(|(lane, _)| dynamic(*lane))
    }

    pub fn allocates(self) -> bool {
        matches!(self.contract().output, Lane::Text | Lane::Strings)
            || matches!(self, Self::FileSize | Self::NativeInt | Self::HttpRespond)
    }
}

#[derive(Default)]
pub struct Output {
    pub number: i64,
    pub high: i64,
    pub text: Option<String>,
    pub items: Vec<String>,
}

impl Output {
    fn scalar(number: i64) -> Self {
        Self {
            number,
            ..Self::default()
        }
    }
    fn text(text: String) -> Self {
        Self {
            number: text.len() as i64,
            text: Some(text),
            ..Self::default()
        }
    }
    fn strings(items: Vec<String>) -> Self {
        Self {
            number: items.len() as i64,
            items,
            ..Self::default()
        }
    }
}

fn pieces<'a>(values: impl Iterator<Item = &'a str>) -> Result<Output, i32> {
    let mut out = Parts::default();
    for value in values {
        out.push(value);
        if out.bytes > INPUT_LIMIT {
            return Err(TEXT_ERROR);
        }
    }
    Ok(Output::strings(out.values))
}

#[derive(Default)]
pub struct Parts {
    values: Vec<String>,
    bytes: usize,
}

impl Parts {
    pub fn push(&mut self, value: &str) {
        if self.bytes > INPUT_LIMIT {
            return;
        }
        self.bytes += value.len();
        if self.values.len() >= LIMIT {
            self.bytes = INPUT_LIMIT + 1;
        }
        if self.bytes <= INPUT_LIMIT {
            self.values.push(value.to_owned());
        }
    }
}

fn joined(parts: &Parts, separator: &str) -> Result<Output, i32> {
    if parts.bytes > INPUT_LIMIT {
        return Err(TEXT_ERROR);
    }
    let values = &parts.values;
    let size = parts.bytes.saturating_add(
        separator
            .len()
            .saturating_mul(values.len().saturating_sub(1)),
    );
    if size > INPUT_LIMIT {
        return Err(TEXT_ERROR);
    }
    Ok(Output::text(values.join(separator)))
}

fn replaced(op: Op, input: &str, pattern: &str, replacement: &str) -> Result<Output, i32> {
    if pattern.is_empty() {
        return Err(TEXT_ERROR);
    }
    if op != Op::Replace {
        // A rightmost match can overlap one found by a left-to-right scan.
        let found = if op == Op::ReplaceLast {
            input.rsplit_once(pattern)
        } else {
            input.split_once(pattern)
        };
        let (head, insert, tail) = match found {
            Some((head, tail)) => (head, replacement, tail),
            None => (input, "", ""),
        };
        if head.len() + insert.len() + tail.len() > INPUT_LIMIT {
            return Err(TEXT_ERROR);
        }
        return Ok(Output::text([head, insert, tail].concat()));
    }
    let mut out = String::new();
    let mut rest = input;
    while let Some((head, tail)) = rest.split_once(pattern) {
        if out.len() + head.len() + replacement.len() > INPUT_LIMIT {
            return Err(TEXT_ERROR);
        }
        out.push_str(head);
        out.push_str(replacement);
        rest = tail;
    }
    if out.len() + rest.len() > INPUT_LIMIT {
        return Err(TEXT_ERROR);
    }
    out.push_str(rest);
    Ok(Output::text(out))
}

fn radix(base: i64) -> Result<u32, i32> {
    if !(2..=36).contains(&base) {
        return Err(TEXT_ERROR);
    }
    Ok(base as u32)
}

fn int_text_radix(value: i64, base: u32) -> String {
    let base = u64::from(base);
    let mut n = value.unsigned_abs();
    let mut digits = Vec::with_capacity(65);
    loop {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % base) as usize]);
        n /= base;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        digits.push(b'-');
    }
    digits.reverse();
    String::from_utf8(digits).expect("ASCII digits")
}

const MILLIS_PER_DAY: i64 = 86_400_000;
const UNIX_EPOCH_DAY: i64 = 719_468; // Days since 0000-03-01.

// Split elapsed days into Gregorian 400-year eras starting on March 1.
// Euclidean division keeps the time of day nonnegative before 1970.
fn utc(ms: i64) -> Result<String, i32> {
    let days = ms.div_euclid(MILLIS_PER_DAY) + UNIX_EPOCH_DAY;
    let d = days.rem_euclid(146_097);
    let y = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let ord = d - (365 * y + y / 4 - y / 100);
    let m = (5 * ord + 2) / 153;
    let day = ord - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = days.div_euclid(146_097) * 400 + y + i64::from(month <= 2);
    if !(0..=9999).contains(&year) {
        return Err(CLOCK_ERROR);
    }
    let t = ms.rem_euclid(MILLIS_PER_DAY);
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3_600_000,
        t / 60000 % 60,
        t / 1000 % 60,
        t % 1000
    ))
}

fn parse_utc(input: &str) -> Result<i64, i32> {
    let mut bytes = input.bytes();
    let mut field = |width, separator| {
        let mut value = 0;
        for _ in 0..width {
            let digit = bytes.next().filter(u8::is_ascii_digit).ok_or(CLOCK_ERROR)?;
            value = value * 10 + i64::from(digit - b'0');
        }
        if bytes.next() != Some(separator) {
            return Err(CLOCK_ERROR);
        }
        Ok(value)
    };
    let year = field(4, b'-')?;
    let month = field(2, b'-')?;
    let day = field(2, b'T')?;
    let hour = field(2, b':')?;
    let minute = field(2, b':')?;
    let second = field(2, b'.')?;
    let millis = field(3, b'Z')?;
    if bytes.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return Err(CLOCK_ERROR);
    }
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return Err(CLOCK_ERROR),
    };
    if !(1..=last).contains(&day) {
        return Err(CLOCK_ERROR);
    }
    // Invert utc's March-based calendar. January and February of year
    // zero belong to year -1, so the leap-day counts need floor division.
    let y = year - i64::from(month <= 2);
    let m = (month + 9) % 12;
    let years = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400);
    let days = years + (153 * m + 2) / 5 + day - 1 - UNIX_EPOCH_DAY;
    Ok(days * MILLIS_PER_DAY + hour * 3_600_000 + minute * 60_000 + second * 1000 + millis)
}

fn split_extension(name: &str) -> (&str, &str) {
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty() && name != "..")
        .unwrap_or((name, ""))
}

// Child names conservatively reserve any ASCII character followed by ':'.
fn reserved_drive_prefix(part: &str) -> bool {
    part.as_bytes().get(1) == Some(&b':')
}

fn drive_length(path: &str) -> usize {
    if reserved_drive_prefix(path) && path.as_bytes()[0].is_ascii_alphabetic() {
        2
    } else {
        0
    }
}

fn normalize_path(path: &str) -> Result<String, i32> {
    if path.len() > INPUT_LIMIT || path.contains('\0') {
        return Err(PATH_ERROR);
    }
    let (drive, rest) = path.split_at(drive_length(path));
    let tail = rest.trim_start_matches(['/', '\\']);
    let separators = rest.len() - tail.len();
    let mut parts = tail.split(['/', '\\']).filter(|s| !s.is_empty());
    let mut out = String::with_capacity(path.len());
    out.push_str(drive);
    if drive.is_empty() && separators == 2 && !tail.is_empty() {
        let server = parts.next().ok_or(PATH_ERROR)?;
        let share = parts.next().ok_or(PATH_ERROR)?;
        if matches!(server, "." | ".." | "?") || matches!(share, "." | "..") {
            return Err(PATH_ERROR);
        }
        out.push_str("//");
        out.push_str(server);
        out.push('/');
        out.push_str(share);
    } else if separators > 0 {
        out.push('/');
    }
    // The output doubles as the stack. A root or a leading run of parents
    // cannot be popped. Reverse scans only visit components that we remove.
    let mut floor = out.len();
    for part in parts {
        if part == "." {
            continue;
        }
        if part == ".." {
            if out.len() > floor {
                let cut = out[floor..].rfind('/').unwrap_or(0);
                out.truncate(floor + cut);
                continue;
            }
            if separators > 0 {
                continue;
            }
        }
        if out.len() > drive.len() && !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(part);
        if part == ".." {
            floor = out.len();
        }
    }
    if out.is_empty() {
        out.push('.');
    } else if drive.is_empty() && drive_length(&out) > 0 {
        // Removing a prefix such as "a/../" must not introduce a drive.
        out.insert_str(0, "./");
    }
    Ok(out)
}

fn edit_path(op: Op, path: &str, replacement: &str) -> Result<String, i32> {
    // A trailing separator leaves no file name to edit.
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    if matches!(name, "" | "." | "..")
        || path.contains('\0')
        || replacement.contains(['\0', '/', '\\'])
    {
        return Err(PATH_ERROR);
    }
    let prefix = &path[..path.len() - name.len()];
    let (base, dot, suffix) = if op == Op::WithExtension {
        let (stem, _) = split_extension(name);
        if replacement.contains('.') || (replacement.is_empty() && matches!(stem, "." | "..")) {
            return Err(PATH_ERROR);
        }
        (
            stem,
            if replacement.is_empty() { "" } else { "." },
            replacement,
        )
    } else {
        if matches!(replacement, "" | "." | "..") || reserved_drive_prefix(replacement) {
            return Err(PATH_ERROR);
        }
        let suffix = if op == Op::WithStem {
            // Keep the original dot even when the extension is empty.
            &name[split_extension(name).0.len()..]
        } else {
            ""
        };
        (replacement, "", suffix)
    };
    if prefix.len() + base.len() + dot.len() + suffix.len() > INPUT_LIMIT {
        return Err(PATH_ERROR);
    }
    Ok(format!("{prefix}{base}{dot}{suffix}"))
}

fn entries(grants: &Grants, path: &str) -> Option<Output> {
    if grants.allow_list.as_deref()? != path || !std::fs::symlink_metadata(path).ok()?.is_dir() {
        return None;
    }
    let mut items = vec![];
    let mut bytes = 0;
    for entry in std::fs::read_dir(path).ok()? {
        let name = entry.ok()?.file_name().into_string().ok()?;
        bytes += name.len();
        if bytes > INPUT_LIMIT || items.len() == LIMIT {
            return None;
        }
        items.push(name);
    }
    items.sort_unstable();
    Some(Output::strings(items))
}

// Text accepts an initial plus and leading zeroes. Like JSON, it requires
// digits on both sides of a decimal point and a complete decimal exponent.
fn numeric_token(input: &str) -> Result<&str, i32> {
    fn unsigned(s: &str) -> &str {
        s.strip_prefix(['+', '-']).unwrap_or(s)
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if input.len() > INPUT_LIMIT {
        return Err(TEXT_ERROR);
    }
    let mut base = unsigned(input);
    if let Some((mantissa, exponent)) = base.split_once(['e', 'E']) {
        if !digits(unsigned(exponent)) {
            return Err(TEXT_ERROR);
        }
        base = mantissa;
    }
    let valid = match base.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(base),
    };
    valid.then_some(input).ok_or(TEXT_ERROR)
}

pub fn parse_decimal(input: &str) -> Result<Output, i32> {
    let value = crate::decimal::Decimal::from_token(numeric_token(input)?)
        .ok_or(TEXT_ERROR)?
        .0;
    Ok(Output {
        high: (value >> 64) as i64,
        ..Output::scalar(value as i64)
    })
}

pub fn invoke(
    op: Op,
    grants: &Grants,
    [a, b]: [i64; 2],
    [x, y, z]: [&str; 3],
    items: &Parts,
    bytes: &[u8],
) -> Result<Output, i32> {
    use Op::*;
    use Output as Out;
    let number = Out::scalar;
    let text = Out::text;
    let trimmed = || x.trim_end_matches(['/', '\\']);
    let basename = || trimmed().rsplit(['/', '\\']).next().unwrap_or_default();
    Ok(match op {
        HttpMethod | HttpTarget | HttpBody | HttpRespond => {
            let request = grants.http.as_ref().ok_or(HTTP_ERROR)?;
            match op {
                HttpMethod => text(request.method.clone()),
                HttpTarget => text(request.target.clone()),
                HttpBody => text(request.body.clone()),
                _ => {
                    request.respond(a, x, y).ok_or(HTTP_ERROR)?;
                    number(0)
                }
            }
        }
        NativeInt | NativeText => {
            if items.bytes > INPUT_LIMIT {
                return Err(NATIVE_ERROR);
            }
            let response =
                crate::transport::native(grants.allow_native.as_deref(), x, y, &items.values)
                    .ok_or(NATIVE_ERROR)?;
            if op == NativeInt {
                let value = response.parse::<i64>().map_err(|_| NATIVE_ERROR)?;
                if value.to_string() != response {
                    return Err(NATIVE_ERROR);
                }
                number(value)
            } else {
                text(response)
            }
        }
        Args => Out::strings(grants.arguments.clone()),
        Env => {
            if grants.allow_env.as_deref() != Some(x) || x.is_empty() || x.contains(['=', '\0']) {
                return Err(ENV_ERROR);
            }
            let s = std::env::var(x).map_err(|_| ENV_ERROR)?;
            if s.len() > INPUT_LIMIT {
                return Err(ENV_ERROR);
            }
            text(s)
        }
        Millis => {
            if !grants.allow_clock {
                return Err(CLOCK_ERROR);
            }
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| CLOCK_ERROR)?;
            number(i64::try_from(t.as_millis()).map_err(|_| CLOCK_ERROR)?)
        }
        Utc => text(utc(a)?),
        ParseUtc => number(parse_utc(x)?),
        FileSize => {
            if !grants.allow_read.contains(x) {
                return Err(FILE_ERROR);
            }
            let metadata = std::fs::symlink_metadata(x).map_err(|_| FILE_ERROR)?;
            if !metadata.is_file() {
                return Err(FILE_ERROR);
            }
            number(i64::try_from(metadata.len()).map_err(|_| FILE_ERROR)?)
        }
        List => entries(grants, x).ok_or(FILE_ERROR)?,
        Trim => text(x.trim().to_owned()),
        TrimStart => text(x.trim_start().to_owned()),
        TrimEnd => text(x.trim_end().to_owned()),
        Blank => number(i64::from(x.chars().all(char::is_whitespace))),
        Ascii => number(i64::from(x.is_ascii())),
        Lines => pieces(x.lines())?,
        Split => {
            if y.is_empty() {
                return Err(TEXT_ERROR);
            }
            pieces(x.split(y))?
        }
        Join => joined(items, x)?,
        Concat => {
            if x.len() + y.len() > INPUT_LIMIT {
                return Err(TEXT_ERROR);
            }
            text(x.to_owned() + y)
        }
        Replace | ReplaceFirst | ReplaceLast => replaced(op, x, y, z)?,
        Count => {
            if y.is_empty() {
                return Err(TEXT_ERROR);
            }
            number(x.matches(y).count() as i64)
        }
        Repeat => {
            // The count is in the second argument slot. Check it before narrowing.
            if b < 0 || (!x.is_empty() && b > (INPUT_LIMIT / x.len()) as i64) {
                return Err(TEXT_ERROR);
            }
            text(if x.is_empty() {
                String::new()
            } else {
                x.repeat(b as usize)
            })
        }
        Starts => number(i64::from(x.starts_with(y))),
        Ends => number(i64::from(x.ends_with(y))),
        RemovePrefix => text(x.strip_prefix(y).unwrap_or(x).to_owned()),
        RemoveSuffix => text(x.strip_suffix(y).unwrap_or(x).to_owned()),
        Lower => text(x.to_ascii_lowercase()),
        Upper => text(x.to_ascii_uppercase()),
        Compare => number(x.cmp(y) as i64),
        Parse => number(x.parse().map_err(|_| TEXT_ERROR)?),
        ParseDecimal => parse_decimal(x)?,
        ParseFloat => {
            let value = crate::numbers::float_token(numeric_token(x)?).ok_or(TEXT_ERROR)?;
            number(value.to_bits() as i64)
        }
        ParseRadix => number(i64::from_str_radix(x, radix(b)?).map_err(|_| TEXT_ERROR)?),
        FromUtf8 => {
            if bytes.len() > INPUT_LIMIT {
                return Err(TEXT_ERROR);
            }
            text(
                std::str::from_utf8(bytes)
                    .map_err(|_| TEXT_ERROR)?
                    .to_owned(),
            )
        }
        IntText => text(a.to_string()),
        IntTextRadix => text(int_text_radix(a, radix(b)?)),
        FloatText => text(crate::numbers::float_text(f64::from_bits(a as u64))),
        DecimalText => text(
            crate::decimal::Decimal::unpack(a, b)
                .expect("checked Decimal")
                .to_string(),
        ),
        PathName => text(basename().to_owned()),
        Parent => {
            let path = trimmed();
            let end = path.rfind(['/', '\\']).unwrap_or_default();
            let parent = if end == 0 && x.starts_with(['/', '\\']) {
                &x[..1]
            } else {
                &path[..end]
            };
            text(parent.to_owned())
        }
        Stem => text(split_extension(basename()).0.to_owned()),
        Extension => text(split_extension(basename()).1.to_owned()),
        WithName | WithStem | WithExtension => text(edit_path(op, x, y)?),
        PathAbsolute => number(i64::from(x[drive_length(x)..].starts_with(['/', '\\']))),
        PathNormalize => text(normalize_path(x)?),
        PathJoin => {
            let sep = if x.is_empty() || x.ends_with(['/', '\\']) {
                ""
            } else {
                "/"
            };
            if x.contains('\0')
                || y.contains('\0')
                || y.is_empty()
                || y.starts_with(['/', '\\'])
                || reserved_drive_prefix(y)
                || x.len() + y.len() + sep.len() > INPUT_LIMIT
            {
                return Err(PATH_ERROR);
            }
            text(format!("{x}{sep}{y}").replace('\\', "/"))
        }
        Sqrt => {
            let n = f64::from_bits(a as u64).sqrt();
            if !n.is_finite() {
                return Err(7);
            }
            number(n.to_bits() as i64)
        }
    })
}

#[test]
fn text_numeric_tokens_allow_exactly_the_input_limit() {
    let mut token = "0".repeat(INPUT_LIMIT);
    assert_eq!(numeric_token(&token).unwrap().len(), INPUT_LIMIT);
    token.push('0');
    assert_eq!(numeric_token(&token).err(), Some(TEXT_ERROR));
}

#[test]
fn path_normalization_limits_the_input_before_collapsing_separators() {
    let mut value = "猫".repeat((INPUT_LIMIT - 1) / 3);
    value.push('/');
    assert_eq!(value.len(), INPUT_LIMIT);
    assert_eq!(normalize_path(&value).unwrap().len(), INPUT_LIMIT - 1);
    value.push('/');
    assert_eq!(normalize_path(&value), Err(PATH_ERROR));
}

#[test]
fn text_removal_can_keep_more_than_the_input_limit() {
    let large = format!("x{}x", "é".repeat(INPUT_LIMIT / 2));
    for op in [Op::RemovePrefix, Op::RemoveSuffix] {
        let result = invoke(
            op,
            &Grants::default(),
            [0, 0],
            [&large, "x", ""],
            &Parts::default(),
            &[],
        )
        .unwrap();
        assert_eq!(result.number, INPUT_LIMIT as i64 + 1);
    }
}

#[test]
fn text_limits_count_output_bytes_after_splitting_and_replacing() {
    let half = "é".repeat(INPUT_LIMIT / 4);
    let mut input = format!("{half}\r\n{half}");
    assert_eq!(pieces(input.lines()).unwrap().number, 2);
    assert_eq!(pieces(input.split("\r\n")).unwrap().number, 2);
    assert_eq!(pieces(input.split('\n')).err(), Some(TEXT_ERROR));
    for op in [Op::Replace, Op::ReplaceFirst, Op::ReplaceLast] {
        assert_eq!(replaced(op, &input, "\r\n", "\n").err(), Some(TEXT_ERROR));
        assert_eq!(replaced(op, &input, "absent", "").err(), Some(TEXT_ERROR));
        assert_eq!(
            replaced(op, &input, "\r\n", "").unwrap().number,
            INPUT_LIMIT as i64
        );
    }
    input.push('X');
    assert_eq!(pieces(input.lines()).err(), Some(TEXT_ERROR));

    let input = format!("{half}X{half}X");
    assert_eq!(
        replaced(Op::Replace, &input, "X", "").unwrap().number,
        INPUT_LIMIT as i64
    );
    for op in [Op::ReplaceFirst, Op::ReplaceLast] {
        assert_eq!(replaced(op, &input, "X", "").err(), Some(TEXT_ERROR));
        assert_eq!(replaced(op, "a", "b", &input).unwrap().number, 1);
    }
}
