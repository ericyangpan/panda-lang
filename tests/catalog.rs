//! Check published calls as a client of the capability report.
use panda_lang::{
    Code, check,
    project::{capabilities, find_capabilities},
};
use serde_json::Value;

// Keep nested type arguments together when splitting a parameter list.
fn list(items: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0;
    items
        .split_terminator(move |c| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            c == ',' && depth == 0
        })
        .map(str::trim)
}

fn concrete(ty: &str, method: bool) -> String {
    if let Some((name, args)) = ty.split_once('[') {
        let args = list(args.strip_suffix(']').unwrap())
            .map(|arg| concrete(arg, method))
            .collect::<Vec<_>>();
        return format!("{name}[{}]", args.join(", "));
    }
    scalar(ty, method).to_owned()
}

fn scalar(ty: &str, method: bool) -> &str {
    match ty {
        // Int is ordered, a valid Map key and has both JSON codecs.
        "T" if !method => "Int",
        // Distinguish elements, keys and values from integer indices.
        "T" => "String",
        "K" => "Bool",
        "V" => "Array[Int]",
        "E" => "Overflow",
        other => other,
    }
}

fn rejection(name: &str, source: &str, code: Code) -> Value {
    let Err(issue) = check(source) else {
        panic!("{name} accepted an invalid call:\n{source}");
    };
    assert_eq!(issue.code, code, "{source}\n{issue:?}");
    let details = issue.json(name);
    if matches!(code, Code::ARITY | Code::LABEL | Code::MARKER | Code::TAKE) {
        assert_eq!(details["callee"], name, "{source}\n{details}");
        assert!(details["callSignature"].is_string(), "{source}\n{details}");
    }
    details
}

fn strings(values: &Value) -> Vec<&str> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect()
}

fn check_arguments(name: &str, prefix: &str, params: &[(&str, &str, bool, bool)]) -> String {
    let range = matches!(params, [("_", "start..end", false, false)]);
    let value = |i| {
        if range {
            "start..end".to_owned()
        } else {
            format!("arg{i}")
        }
    };
    let argument = |label: &str, value: &str, take: bool| {
        let marker = if take { "take " } else { "" };
        match label {
            "_" => format!("{marker}{value}"),
            _ => format!("{label}: {marker}{value}"),
        }
    };
    let args = params
        .iter()
        .enumerate()
        .map(|(i, &(label, _, take, _))| argument(label, &value(i), take))
        .collect::<Vec<_>>();
    let probe = |args: &[String]| format!("{prefix}({})\n", args.join(", "));
    let source = probe(&args);
    check(&source).unwrap_or_else(|e| panic!("{source}\n{}", e.render(name, &source)));

    let arity = |args: &[String], expected: usize| {
        let invalid = probe(args);
        let details = rejection(name, &invalid, Code::ARITY);
        assert_eq!(details["expected"], expected, "{invalid}");
        assert_eq!(details["actual"], args.len(), "{invalid}");
    };
    if range {
        // Comma-separated bounds select the zero-argument view.
        arity(&["start".into(), "end".into()], 0);
        for invalid in ["()..end", "start..()"] {
            rejection(name, &probe(&[invalid.into()]), Code::TYPE);
        }
    } else {
        let mut extra = args.clone();
        extra.push("0".into());
        arity(&extra, args.len());
        if let Some((_, fewer)) = args.split_last() {
            arity(fewer, args.len());
        }
    }

    // Every ordinary argument may also be passed without its public label.
    // Exercise both spellings and each optional omission independently.
    let mut minimal = args.clone();
    for (i, &(expected, ty, take, required)) in params.iter().enumerate() {
        let mut wrong = args.clone();
        let actual = if required { "_" } else { "unexpected" };
        if !required && !range {
            minimal[i] = argument("_", &value(i), take);
            let mut mixed = args.clone();
            mixed[i] = minimal[i].clone();
            let labeled = probe(&mixed);
            check(&labeled).unwrap_or_else(|e| panic!("{labeled}\n{}", e.render(name, &labeled)));
        }
        if take {
            wrong[i] = argument(expected, &value(i), false);
            rejection(name, &probe(&wrong), Code::TAKE);
        }
        wrong[i] = argument(actual, &value(i), take);
        let invalid = probe(&wrong);
        let details = rejection(name, &invalid, Code::LABEL);
        assert_eq!(details["argument"], i, "{invalid}");
        assert_eq!(details["expected"], expected, "{invalid}");
        assert_eq!(details["actual"], actual, "{invalid}");
        if !range {
            wrong[i] = argument(expected, if ty == "Unit" { "0" } else { "()" }, take);
            let details = rejection(name, &probe(&wrong), Code::TYPE);
            assert_eq!(details["callee"], name, "{source}\n{details}");
        }
    }
    let minimal = probe(&minimal);
    check(&minimal).unwrap_or_else(|e| panic!("{minimal}\n{}", e.render(name, &minimal)));
    source
}

fn check_call(symbol: &Value, form: &Value) {
    let name = symbol["name"].as_str().unwrap();
    let (owner, member) = name.rsplit_once('.').unwrap_or(("", name));
    let signature = form["signature"].as_str().unwrap();
    let (head, tail) = signature.split_once('(').unwrap();
    let (params, result) = tail.split_once(") -> ").unwrap();
    let receiver = form["receiver"].as_str();
    let instantiate = |ty: &str| concrete(ty, receiver.is_some());

    // Forward typed parameters so an array literal cannot introduce a heap
    // allocation in a caller checking the callee's HeapAlloc guarantee.
    let mut inputs = vec![];
    let mut header = String::new();
    let callee = if let Some(ty) = receiver {
        assert_eq!(head, member, "{signature}");
        assert_eq!(ty.split('[').next().unwrap(), owner, "{name}");
        let (input, expr) = match ty {
            "String.Scalars" => ("String", "item.scalars()"),
            "String.Graphemes" => ("String", "item.graphemes()"),
            _ => (ty, "item"),
        };
        let input = if let Some(local) = input.strip_prefix("std.") {
            let (module, _) = input.rsplit_once('.').unwrap();
            header += &format!("use {module}\n\n");
            local
        } else {
            input
        };
        let access = if member.ends_with('!') { "mut " } else { "" };
        inputs.push(format!("{access}item: {}", instantiate(input)));
        format!("{expr}.{member}")
    } else if owner.is_empty() {
        // The prelude needs no import. In print[T], T describes the
        // accepted argument types and is inferred from the value.
        assert_eq!(
            head.strip_suffix("[T]").unwrap_or(head),
            member,
            "{signature}"
        );
        member.to_owned()
    } else {
        let alias = owner.strip_prefix("std.").unwrap();
        let types = match head.strip_prefix(member) {
            Some("") => "",
            Some("[T]" | "[T: Ordered]" | "[T: Encodable]" | "[T: Decodable]") => "[Int]",
            _ => panic!("unexpected signature for {name}: {signature}"),
        };
        header += &format!("use {owner}\n\n");
        format!("{alias}.{member}{types}")
    };

    let mut parameters = vec![];
    let mut required = false;
    for param in list(params) {
        if param == "*" {
            assert!(!required, "{signature}");
            required = true;
            continue;
        }
        let i = parameters.len();
        if param == "start..end" {
            inputs.extend(["start: Int".into(), "end: Int".into()]);
            parameters.push(("_", param, false, false));
            continue;
        }
        let (label, ty) = param
            .split_once(": ")
            .unwrap_or_else(|| panic!("{signature}"));
        inputs.push(format!("arg{i}: {}", instantiate(ty)));
        let consuming = label.strip_prefix("take ");
        let name = consuming
            .unwrap_or(label)
            .split_whitespace()
            .next()
            .unwrap();
        assert_ne!(name, "_", "{signature}");
        parameters.push((name, ty, consuming.is_some(), required));
    }
    assert!(
        !required || parameters.last().is_some_and(|p| p.3),
        "{signature}"
    );
    header += &format!("fn probe({})\n", inputs.join(", "));
    let fails = strings(&form["fails"])
        .into_iter()
        .map(|ty| scalar(ty, receiver.is_some()))
        .collect::<Vec<_>>();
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

    // Views cannot escape a function. Text segment views can only be inferred.
    let inferred = matches!(result, "String.Scalars" | "String.Graphemes");
    let annotation = if inferred {
        String::new()
    } else {
        format!(": {}", instantiate(result))
    };
    let propagate = if fails.is_empty() { "" } else { "try " };
    let external = if uses.is_empty() { "" } else { "do " };
    let prefix = format!("{header}  let answer{annotation} = {propagate}{external}{callee}");
    let source = check_arguments(name, &prefix, &parameters);
    if receiver.is_some() && owner.starts_with("std.") {
        let invalid = format!("use {owner}\n  {member}\n\nfn main()\n  ()\n");
        rejection(name, &invalid, Code::IMPORT);
    } else if let Some(module) = owner.strip_prefix("std.") {
        // A member import brings only the requested names into scope.
        // Include the module's failure types used by the caller as well.
        let namespace = format!("{owner}.");
        let mut members = vec![member];
        members.extend(fails.iter().filter_map(|ty| ty.strip_prefix(&namespace)));
        members.sort_unstable();
        let (_, body) = source.split_once("\n\n").unwrap();
        let body = body.replace(&format!("{module}."), "");
        let grouped = format!("use {owner}\n  {}\n\n{body}", members.join("\n  "));
        check(&grouped).unwrap_or_else(|e| panic!("{grouped}\n{}", e.render(name, &grouped)));
    }
    if inferred {
        let invalid = source.replace("let answer =", "let answer: Bool =");
        assert_eq!(
            rejection(name, &invalid, Code::TYPE)["actual"],
            result,
            "{invalid}"
        );
    }
    if member.ends_with('!') {
        rejection(name, &source.replacen("mut ", "", 1), Code::MUTATION);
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
fn capability_find_preserves_every_callable_and_its_forms() {
    let catalog = capabilities(None);
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for symbol in catalog.json["symbols"].as_array().unwrap() {
        if symbol["kind"] == "function" {
            let name = symbol["name"].as_str().unwrap();
            let short = name.rsplit('.').next().unwrap().to_ascii_uppercase();
            groups.entry(short).or_default().push(symbol);
        }
    }
    for (short, expected) in groups {
        let result = find_capabilities(&short);
        assert_eq!(
            result.json["symbols"],
            serde_json::json!(expected),
            "{short}"
        );
        let mut lines = result.text.lines();
        for symbol in expected {
            let extra = symbol["additionalForms"].as_array().into_iter().flatten();
            for form in std::iter::once(symbol).chain(extra) {
                let line = lines.next().unwrap();
                let signature = form["signature"].as_str().unwrap();
                assert!(line.contains(signature), "{line}: {signature}");
                let call = line.rsplit("  |  ").next().unwrap();
                assert_eq!(
                    call.starts_with("try "),
                    !strings(&form["fails"]).is_empty(),
                    "{line}"
                );
                assert_eq!(
                    call.trim_start_matches("try ").starts_with("do "),
                    !strings(&symbol["uses"]).is_empty(),
                    "{line}"
                );
            }
        }
        assert_eq!(lines.next(), None, "{short}");
    }
}

#[test]
fn standard_function_catalog_calls_typecheck_with_their_published_contracts() {
    let report = capabilities(None);
    let functions = report.json["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|symbol| symbol["kind"] == "function" && symbol.get("receiver").is_none())
        .collect::<Vec<_>>();
    assert!(!functions.is_empty());
    for function in functions {
        check_call(function, function);
    }
}

#[test]
fn import_candidates_resolve_to_the_published_target_and_signature() {
    let report = capabilities(None);
    let mut by_member = std::collections::BTreeMap::<_, Vec<_>>::new();
    for symbol in report.json["symbols"].as_array().unwrap() {
        let name = symbol["name"].as_str().unwrap();
        if symbol["kind"] == "function"
            && symbol.get("receiver").is_none()
            && name.starts_with("std.")
        {
            by_member
                .entry(name.rsplit('.').next().unwrap())
                .or_default()
                .push(name);
        }
    }
    assert!(!by_member.is_empty());
    for (member, names) in by_member {
        let unique = names.len() == 1;
        for name in names {
            let module = name.rsplit_once('.').unwrap().0;
            for (spelling, path) in [
                (name.strip_prefix("std.").unwrap(), Some(module)),
                (member, unique.then_some(name)),
            ] {
                let source = format!("fn main()\n  discard {spelling}()\n");
                let issue = rejection(name, &source, Code::UNKNOWN);
                assert!(issue.get("suggestions").is_none(), "{issue}");
                let Some(path) = path else {
                    assert!(issue.get("importCandidate").is_none(), "{issue}");
                    continue;
                };
                let candidate = &issue["importCandidate"];
                assert_eq!(candidate["path"], path, "{issue}");
                assert_eq!(candidate["name"], name, "{issue}");
                // Zero arguments can still violate the contract. The
                // resolved call must identify the same public declaration.
                if let Err(error) = check(&format!("use {path}\n{source}")) {
                    let resolved = error.json(name);
                    assert_eq!(resolved["callee"], name, "{resolved}");
                    assert_eq!(resolved["callSignature"], candidate["signature"], "{name}");
                }
            }
        }
    }
}

#[test]
fn instance_method_catalog_calls_typecheck_with_their_published_contracts() {
    let report = capabilities(None);
    let methods = report.json["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|symbol| symbol.get("receiver").is_some())
        .collect::<Vec<_>>();
    assert!(!methods.is_empty());
    for method in methods {
        let forms = method["additionalForms"].as_array().into_iter().flatten();
        for form in std::iter::once(method).chain(forms) {
            check_call(method, form);
        }
    }
}
