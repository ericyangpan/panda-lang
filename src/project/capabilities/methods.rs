//! Public instance calls. A method's qualified catalog identity is a query
//! key. The receiver remains outside the argument list at the call site.
use super::{Item, Serialize, item};

#[derive(Serialize)]
pub(super) struct Form {
    pub receiver: &'static str,
    pub signature: &'static str,
    pub fails: &'static [&'static str],
    pub constraints: &'static [&'static str],
}

impl Form {
    pub(super) fn display(&self) -> String {
        let mut s = self.signature.to_owned();
        if !self.fails.is_empty() {
            s += &format!(" fails {}", self.fails.join(", "));
        }
        if !self.constraints.is_empty() {
            s += &format!("  [{}]", self.constraints.join(", "));
        }
        s
    }
}

fn method(name: &'static str, signature: &'static str) -> Item {
    let (owner, _) = name.rsplit_once('.').unwrap();
    let receiver = match owner {
        "Array" => "Array[T]",
        "Buffer" => "Buffer[T]",
        "View" => "View[T]",
        "Map" => "Map[K, V]",
        "Option" => "Option[T]",
        "Result" => "Result[T, E]",
        _ => owner,
    };
    Item {
        receiver: Some(receiver),
        ..item(name, "function", signature)
    }
}

pub(super) fn add(out: &mut Vec<Item>) {
    for name in ["Array.length", "Buffer.length", "View.length", "Map.length"] {
        out.push(Item {
            constraints: vec!["O(1)"],
            ..method(name, "length() -> Int")
        });
    }
    for name in ["Array.get", "Buffer.get", "View.get"] {
        let mut read = method(name, "get(_ index: Int) -> Option[T]");
        if name != "Array.get" {
            read.additional_forms.push(Form {
                receiver: if name == "View.get" {
                    "View[Byte]"
                } else {
                    "Buffer[Byte]"
                },
                signature: "get(_ index: Int) -> Option[Int]",
                fails: &[],
                constraints: &["a byte reads as an Int from 0 through 255"],
            });
        }
        out.push(read);
    }
    for (name, signature) in [
        ("Array.contains?", "contains?(_ value: T) -> Bool"),
        ("Array.index_of", "index_of(_ value: T) -> Option[Int]"),
        (
            "Array.last_index_of",
            "last_index_of(_ value: T) -> Option[Int]",
        ),
        (
            "Array.starts_with?",
            "starts_with?(_ prefix: Array[T]) -> Bool",
        ),
        ("Array.ends_with?", "ends_with?(_ suffix: Array[T]) -> Bool"),
        ("Array.count", "count(_ value: T) -> Int"),
    ] {
        out.push(Item {
            constraints: vec!["T supports =="],
            forbids: vec!["HeapAlloc"],
            ..method(name, signature)
        });
    }
    for name in ["Array.view", "Buffer.view", "View.view"] {
        let mut view = method(name, "view() -> View[T]");
        view.additional_forms.push(Form {
            receiver: view.receiver.unwrap(),
            signature: "view(start..end) -> View[T]",
            fails: &["Bounds"],
            constraints: &["start and end are Int", "end is exclusive"],
        });
        out.push(view);
    }
    for name in ["Array.set!", "Buffer.set!"] {
        let mut write = method(name, "set!(_ index: Int, _ value: T) -> Unit");
        write.fails.push("Bounds");
        if name == "Buffer.set!" {
            write.additional_forms.push(Form {
                receiver: "Buffer[Byte]",
                signature: "set!(_ index: Int, _ value: Int) -> Unit",
                fails: &["Bounds"],
                constraints: &["value must be from 0 through 255"],
            });
        }
        out.push(write);
    }
    for (name, signature) in [
        ("Map.key_at", "key_at(_ index: Int) -> Option[K]"),
        ("Map.value_at", "value_at(_ index: Int) -> Option[V]"),
    ] {
        out.push(Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec![
                "O(1)",
                "first insertion order",
                "returns None when index < 0 or index >= length()",
            ],
            ..method(name, signature)
        });
    }
    out.extend([
        method("Array.fill!", "fill!(_ value: T) -> Unit"),
        Item {
            constraints: vec!["unavailable on Buffer[Byte]"],
            ..method("Buffer.fill!", "fill!(_ value: T) -> Unit")
        },
        Item {
            constraints: vec!["T is copyable"],
            ..method("Array.append!", "append!(_ value: T) -> Unit")
        },
        method("Array.push!", "push!(take _ value: T) -> Unit"),
        method(
            "Array.append_all!",
            "append_all!(_ values: Array[T]) -> Unit",
        ),
        Item {
            constraints: vec!["returns None for an empty array"],
            ..method("Array.pop!", "pop!() -> Option[T]")
        },
        Item {
            fails: vec!["Bounds"],
            constraints: vec!["0 <= length <= length()"],
            ..method("Array.truncate!", "truncate!(_ length: Int) -> Unit")
        },
        method("Array.clear!", "clear!() -> Unit"),
        Item {
            fails: vec!["Bounds"],
            constraints: vec!["0 <= index < length()"],
            ..method("Array.remove!", "remove!(_ index: Int) -> T")
        },
        Item {
            fails: vec!["Bounds"],
            constraints: vec!["0 <= index <= length()"],
            ..method("Array.insert!", "insert!(_ index: Int, _ value: T) -> Unit")
        },
        Item {
            fails: vec!["Bounds"],
            constraints: vec!["0 <= from <= to <= length()", "to is exclusive"],
            ..method("Array.slice", "slice(from: Int, to: Int) -> Array[T]")
        },
        method("Array.first", "first() -> Option[T]"),
        method("Array.last", "last() -> Option[T]"),
        Item {
            fails: vec!["Bounds"],
            constraints: vec!["both indices must be from 0 through length() - 1"],
            ..method("Array.swap!", "swap!(_ first: Int, _ second: Int) -> Unit")
        },
        method("Array.reverse!", "reverse!() -> Unit"),
        Item {
            constraints: vec!["positive distances rotate left, negative distances rotate right"],
            ..method("Array.rotate!", "rotate!(_ distance: Int) -> Unit")
        },
        method("Array.reversed", "reversed() -> Array[T]"),
        Item {
            fails: vec!["Bounds"],
            ..method("Array.replace!", "replace!(_ index: Int, _ value: T) -> T")
        },
        method("Map.get", "get(_ key: K) -> Option[V]"),
        Item {
            forbids: vec!["HeapAlloc"],
            ..method("Map.contains?", "contains?(_ key: K) -> Bool")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec!["O(1)", "first insertion order"],
            ..method("Map.keys", "keys() -> Array[K]")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec!["O(1)", "first insertion order"],
            ..method("Map.values", "values() -> Array[V]")
        },
        method("Map.set!", "set!(_ key: K, _ value: V) -> Unit"),
        method(
            "Map.replace!",
            "replace!(_ key: K, _ value: V) -> Option[V]",
        ),
        method("Map.remove!", "remove!(_ key: K) -> Option[V]"),
        method("Map.clear!", "clear!() -> Unit"),
        method(
            "Map.get_or_insert!",
            "get_or_insert!(_ key: K, _ value: V) -> V",
        ),
        method("Map.merge!", "merge!(_ other: Map[K, V]) -> Unit"),
        Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec!["fallback is evaluated even for Some"],
            ..method("Option.value_or", "value_or(_ fallback: T) -> T")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..method("Option.some?", "some?() -> Bool")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            ..method("Option.none?", "none?() -> Bool")
        },
        Item {
            fails: vec!["E"],
            constraints: vec!["E is the error type or error set of the argument"],
            ..method("Option.require", "require(_ error: E) -> T")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec!["T cannot be another Result"],
            ..method("Result.ok?", "ok?() -> Bool")
        },
        Item {
            forbids: vec!["HeapAlloc"],
            constraints: vec!["T cannot be another Result"],
            ..method("Result.err?", "err?() -> Bool")
        },
        method("std.json.DecodeError.path", "path() -> String"),
        method("std.json.EncodeError.path", "path() -> String"),
        method("String.bytes", "bytes() -> View[Byte]"),
        method("String.words", "words() -> Array[String]"),
        method("String.scalars", "scalars() -> String.Scalars"),
        method("String.graphemes", "graphemes() -> String.Graphemes"),
        method("String.Scalars.count", "count() -> Int"),
        method("String.Graphemes.count", "count() -> Int"),
        method("String.contains?", "contains?(_ pattern: String) -> Bool"),
    ]);
}
