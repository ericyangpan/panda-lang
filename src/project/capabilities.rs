//! Compiler profile shared by import resolution, the CLI and editor clients.
mod methods;

use super::Answer;
use crate::{
    Diagnostic, ir,
    records::BUILTIN_ERRORS,
    standard::{Lane, OPS},
};
use serde::Serialize;
use serde_json::json;
use std::sync::LazyLock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Item {
    pub name: &'static str,
    pub kind: &'static str,
    pub signature: String,
    pub uses: Vec<&'static str>,
    pub fails: Vec<&'static str>,
    pub forbids: Vec<&'static str>,
    pub constraints: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    additional_forms: Vec<methods::Form>,
}

fn item(name: &'static str, kind: &'static str, signature: impl Into<String>) -> Item {
    Item {
        name,
        kind,
        signature: signature.into(),
        uses: vec![],
        fails: vec![],
        forbids: vec![],
        constraints: vec![],
        receiver: None,
        additional_forms: vec![],
    }
}
fn lane(t: Lane) -> &'static str {
    match t {
        Lane::Text => "String",
        Lane::Bytes => "View[Byte]",
        Lane::Strings => "Array[String]",
        Lane::Int => "Int",
        Lane::Float => "Float",
        Lane::Decimal => "Decimal",
        Lane::Bool => "Bool",
        Lane::Unit => "Unit",
    }
}
impl Item {
    fn contract(&self, signature: &str, fails: &[&str], constraints: &[&str]) -> String {
        let mut s = signature.to_owned();
        for (k, set) in [
            ("fails", fails),
            ("uses", &self.uses),
            ("forbids", &self.forbids),
        ] {
            if !set.is_empty() {
                s += &format!(" {k} {}", set.join(", "));
            }
        }
        if !constraints.is_empty() {
            s += &format!("  [{}]", constraints.join(", "));
        }
        s
    }

    fn primary(&self) -> String {
        self.contract(&self.signature, &self.fails, &self.constraints)
    }

    // Each form has its own failure set. In particular, view() is infallible
    // while view(start..end) needs a handler or propagation.
    fn show_calls(&self, text: &mut String) {
        let module = self
            .name
            .strip_prefix("std.")
            .and_then(|s| s.split_once('.'))
            .map(|(name, _)| name);
        let primary = (
            self.receiver,
            self.signature.as_str(),
            self.fails.as_slice(),
            self.constraints.as_slice(),
        );
        let others = self
            .additional_forms
            .iter()
            .map(|f| (Some(f.receiver), f.signature, f.fails, f.constraints));
        for (receiver, signature, fails, constraints) in std::iter::once(primary).chain(others) {
            if !text.is_empty() {
                text.push('\n');
            }
            if let Some(name) = module {
                *text += &format!("use std.{name}  |  ");
            }
            if let Some(ty) = receiver {
                if self.name.ends_with('!') {
                    *text += "mut ";
                }
                *text += &format!("value: {}  |  ", ty.trim_start_matches("std."));
            }
            if !fails.is_empty() {
                *text += "try ";
            }
            if !self.uses.is_empty() {
                *text += "do ";
            }
            if let Some(owner) = receiver.map(|_| "value").or(module) {
                *text += owner;
                text.push('.');
            }
            // The catalog identifies a type as std.fs.FileError. After a
            // module import its spelling in the caller is fs.FileError.
            let errors = fails
                .iter()
                .map(|s| s.trim_start_matches("std."))
                .collect::<Vec<_>>();
            *text += &self.contract(signature, &errors, constraints);
        }
    }

    pub fn display(&self) -> String {
        let mut s = self.primary();
        for form in &self.additional_forms {
            s += &format!("\n    {}  {}", form.receiver, form.display());
        }
        s
    }

    pub fn method_display(&self, packed: bool) -> String {
        let receiver = self.receiver.expect("instance method");
        if packed
            && let Some(bytes) = self
                .additional_forms
                .iter()
                .find(|form| form.receiver.ends_with("[Byte]"))
        {
            return format!("{}.{}", bytes.receiver, bytes.display());
        }
        let mut s = format!("{receiver}.{}", self.primary());
        for form in self
            .additional_forms
            .iter()
            .filter(|form| form.receiver == receiver)
        {
            s += &format!("\n{receiver}.{}", form.display());
        }
        if packed {
            s.replace("[T]", "[Byte]")
        } else {
            s
        }
    }
}

pub(super) static CATALOG: LazyLock<Vec<Item>> = LazyLock::new(|| {
    let mut out = vec![
        Item {
            constraints: vec!["T is a storable value", "copy on write"],
            ..item("Array", "type", "Array[T]")
        },
        Item {
            constraints: vec![
                "K is Int, String, Bool, a scalar domain or a payload-free enum",
                "V is a storable value",
                "insertion order",
            ],
            ..item("Map", "type", "Map[K, V]")
        },
        Item {
            constraints: crate::diagnostic::BUFFER_ELEMENTS.to_vec(),
            ..item("Buffer", "type", "Buffer[T]")
        },
        Item {
            constraints: crate::diagnostic::BUFFER_ELEMENTS.to_vec(),
            ..item("View", "type", "View[T]")
        },
        item("Option", "type", "Option[T]"),
        item("Result", "type", "Result[T, E]"),
        item("std.collections.Ordered", "type", "interface type Ordered"),
        item("std.json.Encodable", "type", "interface Encodable"),
        item("std.json.Decodable", "type", "interface type Decodable"),
        item(
            "std.collections.sorted",
            "function",
            "sorted[T: Ordered](_ items: Array[T]) -> Array[T]",
        ),
        item(
            "std.collections.sorted?",
            "function",
            "sorted?[T: Ordered](_ items: Array[T]) -> Bool",
        ),
        item(
            "std.collections.min_index",
            "function",
            "min_index[T: Ordered](_ items: Array[T]) -> Option[Int]",
        ),
        item(
            "std.collections.max_index",
            "function",
            "max_index[T: Ordered](_ items: Array[T]) -> Option[Int]",
        ),
        Item {
            constraints: vec!["both inputs sorted by T.before?"],
            ..item(
                "std.collections.merge_sorted",
                "function",
                "merge_sorted[T: Ordered](_ left: Array[T], _ right: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["items sorted by T.before?"],
            ..item(
                "std.collections.lower_bound",
                "function",
                "lower_bound[T: Ordered](_ items: Array[T], _ value: T) -> Int",
            )
        },
        Item {
            constraints: vec!["items sorted by T.before?"],
            ..item(
                "std.collections.upper_bound",
                "function",
                "upper_bound[T: Ordered](_ items: Array[T], _ value: T) -> Int",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.frequencies",
                "function",
                "frequencies[T](_ items: Array[T]) -> Map[T, Int]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.unique",
                "function",
                "unique[T](_ items: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.unique?",
                "function",
                "unique?[T](_ items: Array[T]) -> Bool",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.duplicates",
                "function",
                "duplicates[T](_ items: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.union",
                "function",
                "union[T](_ left: Array[T], _ right: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.intersection",
                "function",
                "intersection[T](_ left: Array[T], _ right: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.difference",
                "function",
                "difference[T](_ left: Array[T], _ right: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.symmetric_difference",
                "function",
                "symmetric_difference[T](_ left: Array[T], _ right: Array[T]) -> Array[T]",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.subset?",
                "function",
                "subset?[T](_ left: Array[T], _ right: Array[T]) -> Bool",
            )
        },
        Item {
            constraints: vec!["T is a Map key"],
            ..item(
                "std.collections.disjoint?",
                "function",
                "disjoint?[T](_ left: Array[T], _ right: Array[T]) -> Bool",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.min",
                "function",
                "min(_ left: Int, _ right: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.max",
                "function",
                "max(_ left: Int, _ right: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.midpoint",
                "function",
                "midpoint(_ a: Int, _ b: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Bounds"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.clamp",
                "function",
                "clamp(_ value: Int, min: Int, max: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item("std.math.abs", "function", "abs(_ value: Int) -> Int")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.math.sign", "function", "sign(_ value: Int) -> Int")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.math.even?", "function", "even?(_ value: Int) -> Bool")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.math.odd?", "function", "odd?(_ value: Int) -> Bool")
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.gcd",
                "function",
                "gcd(_ left: Int, _ right: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.lcm",
                "function",
                "lcm(_ left: Int, _ right: Int) -> Int",
            )
        },
        Item {
            fails: vec!["DivisionByZero", "Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.ceil_div",
                "function",
                "ceil_div(_ dividend: Int, _ divisor: Int) -> Int",
            )
        },
        Item {
            fails: vec!["DivisionByZero", "Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.round_div_even",
                "function",
                "round_div_even(_ dividend: Int, _ divisor: Int) -> Int",
            )
        },
        Item {
            fails: vec!["DivisionByZero", "InexactDivision", "Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.pow",
                "function",
                "pow(_ base: Int, _ exponent: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.sum",
                "function",
                "sum(_ items: Array[Int]) -> Int",
            )
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.product",
                "function",
                "product(_ items: Array[Int]) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.minimum",
                "function",
                "minimum(_ items: Array[Int]) -> Option[Int]",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.math.maximum",
                "function",
                "maximum(_ items: Array[Int]) -> Option[Int]",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.unix_days",
                "function",
                "unix_days(_ millis: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.weekday",
                "function",
                "weekday(_ millis: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.millis_of_day",
                "function",
                "millis_of_day(_ millis: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Bounds", "Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.from_unix_days",
                "function",
                "from_unix_days(_ days: Int, millis_of_day: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.add_days",
                "function",
                "add_days(_ millis: Int, _ days: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.leap_year?",
                "function",
                "leap_year?(_ year: Int) -> Bool",
            )
        },
        Item {
            fails: vec!["Bounds"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.days_in_month",
                "function",
                "days_in_month(year: Int, month: Int) -> Int",
            )
        },
        Item {
            fails: vec!["Bounds", "Overflow"],
            forbids: vec!["HeapAlloc"],
            ..item(
                "std.time.from_date",
                "function",
                "from_date(year: Int, month: Int, day: Int, millis_of_day: Int) -> Int",
            )
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.time.year", "function", "year(_ millis: Int) -> Int")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.time.month", "function", "month(_ millis: Int) -> Int")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..item("std.time.day", "function", "day(_ millis: Int) -> Int")
        },
        Item {
            uses: vec!["Console"],
            constraints: vec!["T is Int, Float, Decimal, Bool or String"],
            ..item("print", "function", "print[T](_ value: T) -> Unit")
        },
        Item {
            uses: vec!["Console"],
            fails: vec!["InputError"],
            ..item("read_stdin", "function", "read_stdin() -> String")
        },
        Item {
            uses: vec!["Console"],
            fails: vec!["InputError"],
            ..item(
                "std.io.read_line",
                "function",
                "read_line() -> Option[String]",
            )
        },
        Item {
            uses: vec!["FileSystem.Read"],
            fails: vec!["std.fs.FileError"],
            ..item("std.fs.read", "function", "read(_ path: String) -> String")
        },
        Item {
            uses: vec!["FileSystem.Read"],
            fails: vec!["std.fs.FileError"],
            ..item(
                "std.fs.read_bytes",
                "function",
                "read_bytes(_ path: String) -> Buffer[Byte]",
            )
        },
        Item {
            uses: vec!["FileSystem.Write"],
            fails: vec!["std.fs.FileError"],
            ..item(
                "std.fs.create",
                "function",
                "create(_ path: String, data: View[Byte]) -> Unit",
            )
        },
        Item {
            uses: vec!["Network"],
            fails: vec!["std.net.NetworkError"],
            constraints: vec!["GET --allow-http <exact URL> or --mock-network <response>"],
            ..item(
                "std.net.request",
                "function",
                "request(_ key: String) -> String",
            )
        },
        Item {
            fails: vec!["std.json.DecodeError"],
            ..item(
                "std.json.validate",
                "function",
                "validate(_ text: String) -> Unit",
            )
        },
        Item {
            fails: vec!["std.json.DecodeError"],
            ..item(
                "std.json.decode",
                "function",
                "decode[T: Decodable](_ text: String) -> T",
            )
        },
        Item {
            fails: vec!["std.json.EncodeError"],
            ..item(
                "std.json.encode",
                "function",
                "encode[T: Encodable](_ value: T) -> String",
            )
        },
        item("HeapAlloc", "cost", "HeapAlloc"),
    ];
    for name in ["Int", "Float", "Decimal", "Bool", "String", "Unit"] {
        out.push(item(name, "type", name));
    }
    for name in [
        "std.text.ascii_digits?",
        "std.text.ascii_letters?",
        "std.text.ascii_alphanumeric?",
    ] {
        let short = name.rsplit('.').next().unwrap();
        out.push(Item {
            forbids: vec!["HeapAlloc"],
            ..item(name, "function", format!("{short}(_ text: String) -> Bool"))
        });
    }
    methods::add(&mut out);
    for &(name, _) in BUILTIN_ERRORS {
        out.push(item(name, "type", name.rsplit('.').next().unwrap()));
    }
    for name in crate::effects::CAPABILITIES {
        out.push(item(name, "effect", *name));
    }
    for &op in OPS {
        let c = op.contract();
        // Only a checked binding package can construct an FFI operation.
        if c.name.starts_with("std.ffi.") {
            continue;
        }
        let args = c
            .inputs
            .iter()
            .enumerate()
            .map(|(i, &(ty, label))| {
                let name = label
                    .map(String::from)
                    .unwrap_or_else(|| format!("_ arg{}", i + 1));
                format!("{name}: {}", lane(ty))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let short = c.name.rsplit('.').next().unwrap();
        let fails = c
            .failure
            .map(|tag| BUILTIN_ERRORS.iter().find(|&&(_, n)| n == tag).unwrap().0);
        out.push(Item {
            uses: c.effect.into_iter().collect(),
            fails: fails.into_iter().collect(),
            forbids: if c.effect.is_none() && !op.allocates() {
                vec!["HeapAlloc"]
            } else {
                vec![]
            },
            ..item(
                c.name,
                "function",
                format!("{short}({args}) -> {}", lane(c.output)),
            )
        });
    }
    out.sort_by_key(|i| i.name);
    out
});

pub(super) fn instance_methods(
    receiver: &str,
) -> impl Iterator<Item = (&'static str, &'static Item)> {
    CATALOG.iter().filter_map(move |item| {
        item.receiver?;
        let (owner, name) = item.name.rsplit_once('.')?;
        (owner == receiver).then_some((name, item))
    })
}

// Diagnostics must use the same public contracts as hover and capabilities.
// In particular the internal helper signature includes a synthetic receiver.
pub(crate) fn call_diagnostic(
    issue: Diagnostic,
    key: &str,
    receiver: Option<(&str, bool)>,
) -> Diagnostic {
    if key.starts_with('$') {
        return issue;
    }
    if let Some((owner, packed)) = receiver {
        let member = key.trim_end_matches("..").rsplit('.').next().unwrap();
        if let Some((_, item)) = instance_methods(owner).find(|(name, _)| *name == member) {
            return issue
                .field("callee", item.name)
                .field("callSignature", item.method_display(packed));
        }
        return issue;
    }
    let issue = issue.field("callee", key);
    if let Ok(i) = CATALOG.binary_search_by_key(&key, |item| item.name)
        && CATALOG[i].kind == "function"
    {
        return issue.field("callSignature", CATALOG[i].display());
    }
    issue
}

/// An exact unique catalog match is one possible interpretation of a name,
/// never evidence of the caller's intent or permission to change an import.
pub(crate) fn import_candidate(
    issue: Diagnostic,
    module: Option<&str>,
    member: &str,
    kind: &str,
) -> Diagnostic {
    let mut matches = CATALOG.iter().filter(|item| {
        item.kind == kind
            && item.receiver.is_none()
            && item.name.strip_prefix("std.").is_some_and(|path| {
                path.rsplit_once('.').is_some_and(|(owner, name)| {
                    name == member && module.is_none_or(|m| m == owner)
                })
            })
    });
    if let (Some(item), None) = (matches.next(), matches.next()) {
        let path = if module.is_some() {
            item.name.rsplit_once('.').unwrap().0
        } else {
            item.name
        };
        return issue.field(
            "importCandidate",
            json!({"path":path, "name":item.name, "signature":item.display()}),
        );
    }
    issue
}

const COMPILER: &str = env!("CARGO_PKG_VERSION");

/// Find all callable contracts for one complete, unqualified name.
pub fn find_capabilities(name: &str) -> Answer {
    let symbols: Vec<_> = CATALOG
        .iter()
        .filter(|i| {
            let short = i.name.rsplit('.').next().unwrap();
            i.kind == "function" && short.eq_ignore_ascii_case(name)
        })
        .collect();
    let mut text = String::new();
    for item in &symbols {
        item.show_calls(&mut text);
    }
    if symbols.is_empty() {
        text += "No matching functions or methods.";
    }
    let mut answer = report(Some(name), &symbols, text);
    answer.json["mode"] = json!("find");
    answer
}

pub fn capabilities(filter: Option<&str>) -> Answer {
    let symbols: Vec<_> = CATALOG
        .iter()
        .filter(|i| {
            filter.is_none_or(|q| {
                i.name == q
                    || i.name
                        .strip_prefix(q)
                        .is_some_and(|rest| rest.starts_with('.'))
            })
        })
        .collect();
    let mut text = format!("Panda {COMPILER}   wasm, native");
    for i in &symbols {
        text += &format!("\n{}  {}", i.name, i.display());
    }
    if symbols.is_empty() {
        text += "\nNo matching compiler capabilities.";
    }
    report(filter, &symbols, text)
}

fn report(filter: Option<&str>, symbols: &[&Item], text: String) -> Answer {
    let mut json = json!({"version":1,"ok":true,"compiler":COMPILER,
        "targets":["wasm","native"], "filter":filter, "symbols":symbols,
        "limits":{"collectionLength":ir::MAX_LENGTH,"diagnostics":crate::check::MAX_DIAGNOSTICS, "inputBytes":crate::INPUT_LIMIT}});
    if filter.is_none() {
        use crate::lexer;
        let mut symbols: Vec<_> = lexer::SYMBOLS.chars().map(|c| c.to_string()).collect();
        symbols.extend(lexer::COMPOUND_SYMBOLS.iter().map(|s| s.to_string()));
        symbols.sort_unstable();
        let mut reserved = crate::parser::RESERVED_WORDS.to_vec();
        reserved.sort_unstable();
        json["language"] = json!({
            "sourceExtension": super::names::SOURCE_SUFFIX,
            "reservedWords": reserved,
            "symbols": symbols,
            "lineComment": lexer::LINE_COMMENT,
            "stringDelimiter": lexer::STRING_DELIMITER,
            "escapeCodes": lexer::ESCAPES.iter().map(|&(key, _)| key).collect::<Vec<_>>(),
            "identifierSuffixes": lexer::WORD_SUFFIXES,
        });
    }
    Answer { text, json }
}
