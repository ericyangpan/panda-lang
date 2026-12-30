//! Check the published standard functions as a client of the capability report.
use panda_lang::{Code, check, project::capabilities};
use serde_json::Value;

fn concrete(ty: &str, generic: bool) -> &str {
    if !generic {
        return ty;
    }
    // Int is ordered, a valid Map key and has both JSON codecs.
    match ty {
        "T" => "Int",
        "Array[T]" => "Array[Int]",
        "Map[T, Int]" => "Map[Int, Int]",
        other => other,
    }
}

fn rejection(name: &str, source: &str, code: Code) -> Value {
    let Err(issue) = check(source) else {
        panic!("{name} accepted an invalid call:\n{source}");
    };
    assert_eq!(issue.code, code, "{source}\n{issue:?}");
    issue.json(name)
}

fn strings(values: &Value) -> Vec<&str> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect()
}

fn check_call(symbol: &Value) {
    let name = symbol["name"].as_str().unwrap();
    let (module, member) = name.rsplit_once('.').unwrap();
    let alias = module.strip_prefix("std.").unwrap();
    let signature = symbol["signature"].as_str().unwrap();
    let (head, tail) = signature.split_once('(').unwrap();
    let (params, result) = tail.split_once(") -> ").unwrap();
    let generic = match head.strip_prefix(member) {
        Some("") => false,
        Some("[T]" | "[T: Ordered]" | "[T: Encodable]" | "[T: Decodable]") => true,
        _ => panic!("unexpected signature for {name}: {signature}"),
    };
    let types = if generic { "[Int]" } else { "" };

    // Forward typed parameters so an array literal cannot introduce a heap
    // allocation in a caller checking the callee's HeapAlloc guarantee.
    let mut inputs = vec![];
    let mut labels = vec![];
    for (i, param) in params.split_terminator(", ").enumerate() {
        let (label, ty) = param
            .split_once(": ")
            .unwrap_or_else(|| panic!("{signature}"));
        inputs.push(format!("_ arg{i}: {}", concrete(ty, generic)));
        labels.push(label.split_whitespace().next().unwrap());
    }
    let mut header = format!(
        "use {module}\n\nfn probe({}) -> {}\n",
        inputs.join(", "),
        concrete(result, generic)
    );
    let fails = strings(&symbol["fails"]);
    let uses = strings(&symbol["uses"]);
    let forbids = strings(&symbol["forbids"]);
    for (key, values) in [("fails", &fails), ("uses", &uses), ("forbids", &forbids)] {
        if !values.is_empty() {
            let clause = values
                .iter()
                .map(|value| value.trim_start_matches("std."))
                .collect::<Vec<_>>()
                .join(", ");
            header += &format!("  {key} {clause}\n");
        }
    }
    let propagate = if fails.is_empty() { "" } else { "try " };
    let external = if uses.is_empty() { "" } else { "do " };
    let probe = |labels: &[&str]| {
        let args = labels
            .iter()
            .enumerate()
            .map(|(i, &label)| match label {
                "_" => format!("arg{i}"),
                _ => format!("{label}: arg{i}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{header}  {propagate}{external}{alias}.{member}{types}({args})\n")
    };
    let source = probe(&labels);
    check(&source).unwrap_or_else(|e| panic!("{source}\n{}", e.render(name, &source)));

    for (i, &expected) in labels.iter().enumerate() {
        let mut wrong = labels.clone();
        wrong[i] = if expected == "_" { "unexpected" } else { "_" };
        let invalid = probe(&wrong);
        let details = rejection(name, &invalid, Code::LABEL);
        assert_eq!(details["argument"], i, "{invalid}");
        assert_eq!(details["expected"], expected, "{invalid}");
        assert_eq!(details["actual"], wrong[i], "{invalid}");
    }

    // A forwarding function can overdeclare effects or errors. Omitting each
    // marker asks the checker for the exact requirements of the call.
    for (marker, code, field, mut expected) in [
        (propagate, Code::UNHANDLED, "failureTypes", fails),
        (external, Code::MARKER, "requiredEffects", uses),
    ] {
        if !marker.is_empty() {
            let invalid = source.replacen(marker, "", 1);
            let details = rejection(name, &invalid, code);
            let mut actual = strings(&details[field]);
            expected.sort_unstable();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{invalid}");
        }
    }
}

#[test]
fn standard_function_catalog_calls_typecheck_with_their_published_contracts() {
    let report = capabilities(Some("std"));
    let functions = report.json["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|symbol| symbol["kind"] == "function")
        .collect::<Vec<_>>();
    assert!(!functions.is_empty());
    for function in functions {
        check_call(function);
    }
}
