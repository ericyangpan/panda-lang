//! Link ordinary Panda library bodies on demand. Internal names cannot be
//! spelled by application code. The normal checker specializes each call.
use super::*;
use std::borrow::Cow;

pub(super) fn operation(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()? {
        "append!" => Some("append!"),
        "push!" => Some("push!"),
        "append_all!" => Some("append_all!"),
        "replace!" => Some("replace!"),
        "pop!" => Some("pop!"),
        "truncate!" => Some("truncate!"),
        "clear!" => Some("clear!"),
        "remove!" => Some("remove!"),
        "insert!" => Some("insert!"),
        "swap!" => Some("swap!"),
        "reverse!" => Some("reverse!"),
        "rotate!" => Some("rotate!"),
        "slice" => Some("slice"),
        "reversed" => Some("reversed"),
        "merge_sorted" => Some("merge_sorted"),
        "sorted" | "merge" => Some("sorted"),
        "unique" | "key_set" => Some("unique"),
        "unique?" => Some("unique?"),
        "duplicates" | "selected_keys" => Some("duplicates"),
        "union" => Some("union"),
        "intersection" => Some("intersection"),
        "difference" => Some("difference"),
        "symmetric_difference" => Some("symmetric_difference"),
        "subset?" => Some("subset?"),
        "disjoint?" | "disjoint_keys?" => Some("disjoint?"),
        "frequencies" | "increment!" => Some("frequencies"),
        "get_or_insert!" => Some("get_or_insert!"),
        "merge!" => Some("merge!"),
        "set!" | "reindex!" | "insert_at!" | "insert_or_find!" => Some("set!"),
        "close_gap!" | "shift_indices!" => Some("remove!"),
        _ => None,
    }
}

pub(super) fn owned_array_method(name: &str) -> bool {
    matches!(name, "length" | "push!" | "pop!" | "clear!" | "truncate!")
}

pub(super) const ARRAY_SEARCH: &[&str] = &[
    "contains?",
    "index_of",
    "last_index_of",
    "count",
    "starts_with?",
    "ends_with?",
];

pub(super) fn array_search(f: &ast::Function) -> Option<&str> {
    f.name
        .text
        .strip_prefix("$std.array.")
        .filter(|name| ARRAY_SEARCH.contains(name))
}

fn map_type(ty: &ast::Type) -> Option<Span> {
    match ty {
        ast::Type::Applied(n, _) if n.text == "Map" => Some(n.span),
        ast::Type::Applied(_, args) => args.iter().find_map(map_type),
        ast::Type::Result(_, v, _) => map_type(v),
        _ => None,
    }
}

// Resolution has already checked the public catalog. Each mixed module
// needs a single source entry here, regardless of its number of functions.
const MODULES: [(&str, &str); 3] = [
    ("std.math.", include_str!("../../sdk/std/math.panda")),
    ("std.text.", include_str!("../../sdk/std/text.panda")),
    ("std.time.", include_str!("../../sdk/std/time.panda")),
];

pub(super) fn link(module: &ast::Module) -> Result<Cow<'_, ast::Module>> {
    let mut arrays = BTreeMap::new();
    let mut options = BTreeMap::new();
    let mut modules = MODULES.map(|(prefix, source)| (prefix, source, BTreeMap::new()));
    let mut maps = module
        .records
        .iter()
        .flat_map(|r| &r.fields)
        .find_map(|p| map_type(&p.ty))
        .or_else(|| module.domains.iter().find_map(|d| map_type(&d.base)))
        .or_else(|| {
            module
                .enums
                .iter()
                .flat_map(|e| e.payloads.iter().flatten())
                .find_map(|p| map_type(&p.ty))
        });
    for f in &module.functions {
        maps = maps
            .or_else(|| map_type(&f.result))
            .or_else(|| f.params.iter().find_map(|p| map_type(&p.ty)));
        for line in &f.body {
            line.visit(&mut |expr| match &expr.kind {
                ast::Kind::Call {
                    receiver,
                    name,
                    type_args,
                    ..
                } => {
                    if receiver.is_some()
                        && (ARRAY_SEARCH.contains(&name.text.as_str())
                            || matches!(
                                name.text.as_str(),
                                "append!"
                                    | "push!"
                                    | "append_all!"
                                    | "pop!"
                                    | "truncate!"
                                    | "clear!"
                                    | "remove!"
                                    | "insert!"
                                    | "slice"
                                    | "first"
                                    | "last"
                                    | "swap!"
                                    | "reverse!"
                                    | "rotate!"
                                    | "reversed"
                                    | "replace!"
                            ))
                    {
                        arrays.entry(name.text.clone()).or_insert(expr.span);
                    }
                    if receiver.is_some()
                        && matches!(name.text.as_str(), "value_or" | "some?" | "none?")
                    {
                        options.entry(name.text.clone()).or_insert(expr.span);
                    }
                    if name.text.starts_with("std.")
                        && !crate::standard::is_host_function(&name.text)
                    {
                        for (prefix, _, roots) in &mut modules {
                            if let Some(member) = name.text.strip_prefix(*prefix) {
                                roots.entry(member.to_owned()).or_insert(name.span);
                                break;
                            }
                        }
                    }
                    if name.text == "Map" {
                        maps.get_or_insert(name.span);
                    }
                    maps = maps.or_else(|| type_args.iter().find_map(map_type));
                }
                ast::Kind::Assign {
                    annotation: Some(ty),
                    ..
                } => maps = maps.or_else(|| map_type(ty)),
                _ => {}
            });
        }
    }
    let mut result = Cow::Borrowed(module);
    for (prefix, source, roots) in modules {
        let Some(&at) = roots.values().next() else {
            continue;
        };
        let mut sdk = crate::parser::parse_mapped(source, false, |_| at)?.module;
        select(&mut sdk.functions, &roots, false);
        for mut f in sdk.functions {
            f.name.text = format!("{prefix}{}", f.name.text);
            result.to_mut().functions.push(f);
        }
    }
    if let Some(at) = maps {
        for name in ["push!", "remove!", "clear!"] {
            arrays.entry(name.into()).or_insert(at);
        }
        let sdk =
            crate::parser::parse_mapped(include_str!("../../sdk/std/map.panda"), false, |_| at)?;
        for mut f in sdk.module.functions {
            f.name.text = format!("$std.map.{}", method(&f));
            result.to_mut().functions.push(f);
        }
    }
    for (owner, methods, source) in [
        ("array", arrays, include_str!("../../sdk/std/array.panda")),
        (
            "option",
            options,
            include_str!("../../sdk/std/option.panda"),
        ),
    ] {
        let Some(&at) = methods.values().next() else {
            continue;
        };
        let mut sdk = crate::parser::parse_mapped(source, false, |_| at)?.module;
        for f in &mut sdk.functions {
            f.name.text = method(f);
        }
        select(&mut sdk.functions, &methods, true);
        for mut f in sdk.functions {
            f.name.text = format!("$std.{owner}.{}", f.name.text);
            result.to_mut().functions.push(f);
        }
    }
    Ok(result)
}

// Follow calls in the SDK bodies themselves, keeping source order for stable
// function IDs. Only names defined by this bundle can introduce dependencies.
fn select(functions: &mut Vec<ast::Function>, roots: &BTreeMap<String, Span>, methods: bool) {
    let indices: HashMap<_, _> = functions
        .iter()
        .enumerate()
        .map(|(id, f)| (f.name.text.as_str(), id))
        .collect();
    let mut pending: Vec<_> = roots
        .keys()
        .filter_map(|k| indices.get(k.as_str()).copied())
        .collect();
    let mut keep = vec![false; functions.len()];
    while let Some(id) = pending.pop() {
        if keep[id] {
            continue;
        }
        keep[id] = true;
        for line in &functions[id].body {
            line.visit(&mut |expr| {
                if let ast::Kind::Call { receiver, name, .. } = &expr.kind
                    && receiver.is_some() == methods
                    && let Some(&dependency) = indices.get(name.text.as_str())
                {
                    pending.push(dependency);
                }
            });
        }
    }
    let mut selected = keep.into_iter();
    functions.retain(|_| selected.next().unwrap());
}

fn method(f: &ast::Function) -> String {
    let suffix = if f.params[0].access == Access::Mut {
        "!"
    } else {
        ""
    };
    format!("{}{suffix}", f.name.text)
}

const ORDERED: &str = "std.collections.Ordered";
pub(super) fn bundled(f: &ast::Function) -> bool {
    f.name.text.starts_with("$std.")
        || MODULES
            .iter()
            .any(|(prefix, _)| f.name.text.starts_with(prefix))
        || f.name.text.starts_with("std.collections.")
        || f.implementation.as_ref().is_some_and(|i| i.text == ORDERED)
            && f.owner
                .as_ref()
                .is_some_and(|o| matches!(o.text.as_str(), "Int" | "Decimal" | "String"))
}

pub(super) fn intrinsic(key: &str) -> Option<&'static str> {
    match key {
        "even?" => Some("std.math.even?"),
        "gcd" => Some("std.math.gcd"),
        "abs" => Some("std.math.abs"),
        "unix_days" => Some("std.time.unix_days"),
        "millis_of_day" => Some("std.time.millis_of_day"),
        "compose_millis" => Some("std.time.compose_millis"),
        "calendar_div" => Some("std.time.calendar_div"),
        "calendar_mod" => Some("std.time.calendar_mod"),
        "leap_year?" => Some("std.time.leap_year?"),
        "days_in_month" => Some("std.time.days_in_month"),
        "march_start" => Some("std.time.march_start"),
        "calendar_part" => Some("std.time.calendar_part"),
        "advance" => Some("$std.collections.advance"),
        "at" => Some("$std.collections.at"),
        "ordered?" => Some("$std.collections.ordered?"),
        "extreme_index" => Some("$std.collections.extreme_index"),
        "insertion_index" => Some("$std.collections.insertion_index"),
        "merge" => Some("$std.collections.merge"),
        "unique" => Some("std.collections.unique"),
        "key_set" => Some("$std.collections.key_set"),
        "selected_keys" => Some("$std.collections.selected_keys"),
        "disjoint_keys?" => Some("$std.collections.disjoint_keys?"),
        "compare_text" => Some("std.text.compare"),
        _ => codec::intrinsic(key),
    }
}

/// Link the interface before resolving any explicit application implementations.
pub(crate) fn collections_sdk(
    module: &mut ast::Module,
    mut roots: BTreeMap<String, Span>,
) -> Result<()> {
    let Some(&at) = roots.values().min_by_key(|span| span.start) else {
        return Ok(());
    };
    let mut sdk = crate::parser::parse_mapped(
        include_str!("../../sdk/std/collections.panda"),
        false,
        |_| at,
    )?
    .module;
    // Ordered is also usable on its own as a bound or implementation.
    let ordered = roots.get("Ordered").copied().or_else(|| {
        sdk.functions
            .iter()
            .filter(|f| f.bounds.values().any(|b| b.text == "Ordered"))
            .filter_map(|f| roots.get(&f.name.text))
            .min_by_key(|span| span.start)
            .copied()
    });
    if let Some(origin) = ordered {
        for i in &mut sdk.interfaces {
            i.name.text = ORDERED.into();
            i.name.span = origin;
        }
        for f in &sdk.functions {
            if f.owner.is_some() || f.name.text.ends_with("_before?") {
                roots.insert(f.name.text.clone(), origin);
            }
        }
    } else {
        sdk.interfaces.clear();
    }
    select(&mut sdk.functions, &roots, false);
    module.generated_from.get_or_insert(module.functions.len());
    for f in &mut sdk.functions {
        // Members of the same bundle can come from different files.
        f.name.span = roots.get(&f.name.text).copied().unwrap_or(at);
        if let Some(owner) = &mut f.owner {
            owner.text = ORDERED.into();
            owner.span = f.name.span;
        } else if f.name.text.ends_with("_before?") {
            let primitive = match f.params[0].ty {
                ast::Type::Int => "Int",
                ast::Type::Decimal => "Decimal",
                ast::Type::Text => "String",
                _ => unreachable!(),
            };
            let owner = Name {
                text: primitive.into(),
                span: f.name.span,
            };
            let interface = Name {
                text: ORDERED.into(),
                span: f.name.span,
            };
            sdk.implementations.push(ast::Implementation {
                derive: None,
                associated: vec![],
                type_level: true,
                owner: owner.clone(),
                interface: interface.clone(),
            });
            f.name.text = "before?".into();
            f.owner = Some(owner);
            f.implementation = Some(interface);
        } else {
            let prefix = if matches!(
                f.name.text.as_str(),
                "at" | "advance"
                    | "ordered?"
                    | "extreme_index"
                    | "insertion_index"
                    | "merge"
                    | "key_set"
                    | "selected_keys"
                    | "disjoint_keys?"
            ) {
                "$std.collections"
            } else {
                "std.collections"
            };
            f.name.text = format!("{prefix}.{}", f.name.text);
        }
        for bound in f.bounds.values_mut() {
            bound.text = ORDERED.into();
        }
    }
    module.interfaces.extend(sdk.interfaces);
    module.implementations.extend(sdk.implementations);
    module.functions.extend(sdk.functions);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_modules_resolve_host_calls_without_linking_sdk_bodies() {
        let source = r#"use std.math
use std.text
use std.time

fn check_host(_ value: String)
  fails NonFinite, time.ClockError

  discard text.ascii?(value)
  discard try math.sqrt(1.0)
  discard try time.utc(0)
"#;
        let module = crate::parse(source).unwrap();
        assert!(matches!(link(&module).unwrap(), Cow::Borrowed(_)));
        let mixed = format!(
            "{source}  discard text.ascii_digits?(value)\n  discard time.weekday(0)\n  discard math.midpoint(0, 1)\n"
        );
        let module = crate::parse(&mixed).unwrap();
        let linked = link(&module).unwrap();
        let names: Vec<_> = linked
            .functions
            .iter()
            .map(|f| f.name.text.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "check_host",
                "std.math.midpoint",
                "std.math.even?",
                "std.text.ascii_digits?",
                "std.time.unix_days",
                "std.time.weekday"
            ]
        );
        crate::check(&mixed).unwrap();
    }

    #[test]
    fn collection_selection_separates_ordering_from_map_operations() {
        let selected = |name: &str| {
            let mut module = ast::Module::default();
            let roots = BTreeMap::from([(name.to_owned(), Span { start: 0, end: 1 })]);
            collections_sdk(&mut module, roots).unwrap();
            module
        };
        let lookup = selected("lower_bound");
        assert_eq!(lookup.interfaces.len(), 1);
        assert!(
            lookup
                .functions
                .iter()
                .any(|f| f.name.text == "$std.collections.insertion_index")
        );
        assert!(!lookup.functions.iter().any(|f| matches!(
            f.name.text.as_str(),
            "std.collections.upper_bound"
                | "std.collections.sorted"
                | "std.collections.unique"
                | "$std.collections.merge"
        )));
        let sets = selected("union");
        assert!(sets.interfaces.is_empty() && sets.implementations.is_empty());
        assert!(
            sets.functions
                .iter()
                .any(|f| f.name.text == "std.collections.unique")
        );
        assert!(
            sets.functions
                .iter()
                .any(|f| f.name.text == "$std.collections.key_set")
        );
        let order = selected("Ordered");
        assert_eq!(order.interfaces.len(), 1);
        assert_eq!(order.implementations.len(), 3);
        assert!(order.functions.iter().all(|f| f.name.text == "before?"));
    }

    #[test]
    fn sdk_selection_follows_cycles_once_in_source_order_and_respects_receivers() {
        let source = "fn leaf(_ x: Int) -> Int => entry(x)
fn external(_ x: Int) -> Int => x
fn middle(_ x: Int) -> Int => leaf(x)
fn entry(_ x: Int) -> Int => middle(x.external())";
        let module = crate::parser::parse_at(source, 0, false).unwrap().module;
        let roots = BTreeMap::from([("entry".to_owned(), module.functions[3].name.span)]);
        for (methods, expected) in [
            (false, vec!["leaf", "middle", "entry"]),
            (true, vec!["external", "entry"]),
        ] {
            let mut functions = module.functions.clone();
            select(&mut functions, &roots, methods);
            let names: Vec<_> = functions.iter().map(|f| f.name.text.as_str()).collect();
            assert_eq!(names, expected);
        }
    }
}
