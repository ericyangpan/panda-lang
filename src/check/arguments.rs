//! Plan argument binding before type checking or evaluating any argument.
//! Receivers and lifted captures are implicit inputs outside the caller's list.
use super::*;
use crate::constant::Constant;

#[derive(Clone, Default, Eq, PartialEq)]
pub(super) struct Rule {
    pub label: Option<String>,
    pub required: bool,
    pub default: Option<Constant>,
}

impl Rule {
    pub fn ordinary(label: &str) -> Self {
        Self {
            label: Some(label.to_owned()),
            ..Self::default()
        }
    }

    pub fn named(label: &str) -> Self {
        Self {
            required: true,
            ..Self::ordinary(label)
        }
    }

    pub fn declared(types: &Types, p: &ast::Parameter, ty: Type) -> Result<Self> {
        let default = p
            .default
            .as_ref()
            .map(|expr| crate::constant::resolved(expr, &types.constants))
            .transpose()?;
        Self::checked(types, p, ty, default)
    }

    pub fn checked(
        types: &Types,
        p: &ast::Parameter,
        ty: Type,
        value: Option<Constant>,
    ) -> Result<Self> {
        let default = p
            .default
            .as_ref()
            .zip(value)
            .map(|(expr, value)| types.checked_default(expr, ty, &p.name, "parameter", value))
            .transpose()?;
        Ok(Self {
            label: p.label.as_ref().map(|n| n.text.clone()),
            required: p.label_required,
            default,
        })
    }
}

pub(super) enum Input<'a> {
    Supplied(usize, &'a ast::Argument),
    Default(&'a Constant),
}

impl Signature {
    /// Return one input per explicit parameter. Only a label may move the
    /// cursor past defaults. Positional input never searches for a type match.
    pub(super) fn bind<'a>(
        &'a self,
        skip: usize,
        args: &'a [ast::Argument],
        name: &Name,
        key: &str,
    ) -> Result<impl ExactSizeIterator<Item = Input<'a>> + use<'a>> {
        let count = self.params.len() - skip;
        let record = matches!(self.target, Target::Constructor);
        if !record && args.len() != count {
            let min = count
                - self
                    .rules
                    .iter()
                    .skip(skip)
                    .rev()
                    .take_while(|p| p.default.is_some())
                    .count();
            if min == count {
                return Err(argument_count_error(name.span, key, count, args.len()));
            }
            if !(min..=count).contains(&args.len()) {
                return Err(name
                    .span
                    .issue(
                        Code::ARITY,
                        format!(
                            "'{key}' expects {min} to {count} argument(s), found {}",
                            args.len()
                        ),
                    )
                    .with(json!({"expected": min, "maximum": count, "actual": args.len()})));
            }
        }

        // Keep the common case allocation-free. Only materialize omitted slots.
        let mut defaults = Vec::new();
        let mut next = skip;
        let mut cursor = 0;
        for param in skip..self.params.len() {
            let rule = self.rules.get(param);
            let expected = rule.and_then(|p| p.label.as_deref());
            let declared = self.param_spans.get(param).copied();
            let arg = args.get(cursor);
            let supplied = arg.and_then(|a| a.label.as_ref()).map(|l| l.text.as_str());
            // Constructors never bind positionally. A defaulted field can
            // even be private to the defining module.
            if let Some(default) = rule.and_then(|p| p.default.as_ref())
                && (arg.is_none() || (record || supplied.is_some()) && supplied != expected)
            {
                defaults.push((param, default));
                continue;
            }
            let Some(arg) = arg else {
                let kind = if record { "field" } else { "argument" };
                let mut issue = name.span.issue(
                    Code::LABEL,
                    format!("missing {kind} '{}:'", expected.unwrap_or("_")),
                );
                if let Some(at) = declared {
                    issue = issue.note(at, format!("required {kind} declared here"));
                }
                return Err(issue);
            };
            if supplied.is_some() || rule.is_some_and(|p| p.required) {
                check_argument_label(cursor, arg, expected, declared)?;
            }
            next = param + 1;
            cursor += 1;
        }
        if let Some(arg) = args.get(cursor) {
            let at = arg.label.as_ref().map_or(arg.value.span, |l| l.span);
            let (message, note) = if record {
                (
                    "expected an explicit field label in declaration order",
                    "record declared here",
                )
            } else {
                (
                    "expected an unused parameter label in declaration order",
                    "function declared here",
                )
            };
            let actual = arg.label.as_ref().map_or("_", |l| l.text.as_str());
            let mut issue = at
                .issue(Code::LABEL, message)
                .with(json!({"argument":cursor,"actual":actual}));
            if !record {
                let labels = self
                    .rules
                    .iter()
                    .skip(next)
                    .filter_map(|r| r.label.as_deref())
                    .collect::<Vec<_>>();
                issue = issue.field("remainingLabels", json!(labels));
            }
            if let Some(span) = self.span {
                issue = issue.note(span, note);
            }
            return Err(issue);
        }
        let mut defaults = defaults.into_iter().peekable();
        let mut supplied = args.iter().enumerate();
        Ok((skip..self.params.len()).map(move |param| {
            if let Some((_, value)) = defaults.next_if(|&(i, _)| i == param) {
                Input::Default(value)
            } else {
                let (index, arg) = supplied.next().expect("validated argument position");
                Input::Supplied(index, arg)
            }
        }))
    }
}
