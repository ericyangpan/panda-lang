//! Named effects are upper bounds on calls. Resolve aliases before bodies so
//! forward references, duplicates and unused cycles have consistent behavior.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Code,
    ast::{self, Name},
    diagnostic::Result,
};

pub type Effects = BTreeSet<String>;

pub(crate) const CAPABILITIES: &[&str] = &[
    "Console",
    "Clock",
    "Arguments",
    "Environment",
    "FileSystem.Read",
    "FileSystem.Write",
    "Network",
    "Http",
    "Native",
];

fn reserved(name: &str) -> bool {
    CAPABILITIES.contains(&name) || CAPABILITIES.contains(&name.rsplit('.').next().unwrap())
}

/// Transparent groups can be private, but the identities exported after
/// expansion must be accessible to every caller.
pub(crate) fn visible(module: &ast::Module, name: &Name, effects: &Effects) -> Result<()> {
    let visibility = module.visibility(name.span);
    if visibility != ast::Visibility::Private
        && let Some(hidden) = module.interfaces.iter().find(|v| {
            !v.within.is_empty()
                && effects.contains(&v.name.text)
                && module.visibility(v.name.span) < visibility
        })
    {
        return Err(name
            .span
            .issue(
                Code::PRIVATE,
                format!(
                    "contract exposes a less visible capability '{}'",
                    hidden.name.text
                ),
            )
            .note(hidden.name.span, "capability declared here"));
    }
    Ok(())
}

pub(crate) fn display(set: &Effects) -> Effects {
    set.iter()
        .map(|v| v.strip_prefix("$associated|").unwrap_or(v).to_owned())
        .collect()
}

pub fn console() -> Effects {
    Effects::from(["Console".to_owned()])
}

pub struct Aliases<'a> {
    definitions: BTreeMap<&'a str, &'a [Name]>,
    resolved: BTreeMap<String, (Effects, usize)>,
    capabilities: BTreeSet<&'a str>,
    pub ceilings: BTreeMap<String, Effects>,
}

impl<'a> Aliases<'a> {
    pub fn definitions(module: &'a ast::Module) -> Result<Self> {
        let mut aliases = Self {
            definitions: BTreeMap::new(),
            resolved: BTreeMap::new(),
            capabilities: BTreeSet::new(),
            ceilings: BTreeMap::new(),
        };
        for view in &module.interfaces {
            if !view.within.is_empty() {
                if reserved(&view.name.text) {
                    return Err(view
                        .name
                        .span
                        .issue(Code::DUPLICATE, "primitive effect names are reserved"));
                }
                aliases.capabilities.insert(&view.name.text);
            }
        }
        for (name, members) in &module.effects {
            if reserved(&name.text)
                || aliases.capabilities.contains(name.text.as_str())
                || aliases.definitions.insert(&name.text, members).is_some()
            {
                return Err(name
                    .span
                    .issue(Code::DUPLICATE, format!("duplicate effect '{}'", name.text)));
            }
        }
        Ok(aliases)
    }

    pub fn collect(module: &'a ast::Module) -> Result<Self> {
        let mut aliases = Self::definitions(module)?;
        for (name, _) in &module.effects {
            let (effects, _) = aliases.resolve(name, &mut vec![])?;
            visible(module, name, &effects)?;
        }
        for view in &module.interfaces {
            if !view.within.is_empty() {
                let ceiling = aliases.ceiling(&view.within)?;
                aliases.ceilings.insert(view.name.text.clone(), ceiling);
            }
        }
        Ok(aliases)
    }

    fn resolve(&mut self, name: &Name, stack: &mut Vec<String>) -> Result<(Effects, usize)> {
        if CAPABILITIES.contains(&name.text.as_str())
            || self.capabilities.contains(name.text.as_str())
        {
            return Ok((Effects::from([name.text.clone()]), 0));
        }
        if let Some((set, height)) = self.resolved.get(&name.text) {
            if stack.len() + height > 64 {
                return Err(name
                    .span
                    .issue(Code::EFFECT, "effect alias nesting limit exceeded"));
            }
            return Ok((set.clone(), *height));
        }
        let Some(&members) = self.definitions.get(name.text.as_str()) else {
            return Err(name
                .span
                .issue(Code::UNKNOWN, format!("unknown effect '{}'", name.text)));
        };
        if stack.contains(&name.text) {
            stack.push(name.text.clone());
            return Err(name.span.issue(
                Code::EFFECT,
                format!("cyclic effect alias: {}", stack.join(" -> ")),
            ));
        }
        if stack.len() == 64 {
            return Err(name
                .span
                .issue(Code::EFFECT, "effect alias nesting limit exceeded"));
        }
        stack.push(name.text.clone());
        let mut set = Effects::new();
        let mut height = 1;
        for member in members {
            let (effects, child_height) = self.resolve(member, stack)?;
            height = height.max(1 + child_height);
            set.extend(effects);
        }
        stack.pop();
        self.resolved
            .insert(name.text.clone(), (set.clone(), height));
        Ok((set, height))
    }

    pub fn expand(&mut self, names: &[Name]) -> Result<Effects> {
        let mut set = Effects::new();
        for name in names {
            set.extend(self.resolve(name, &mut vec![])?.0);
        }
        Ok(set)
    }

    pub fn ceiling(&mut self, names: &[Name]) -> Result<Effects> {
        let mut set = Effects::new();
        for n in names {
            let items = self.resolve(n, &mut vec![])?.0;
            if items.iter().any(|v| !CAPABILITIES.contains(&v.as_str())) {
                return Err(n.span.issue(
                    Code::EFFECT,
                    "within accepts only primitive effects or groups of primitives",
                ));
            }
            set.extend(items);
        }
        Ok(set)
    }

    /// Open a business capability only at its own checked implementation
    /// boundary. Ordinary functions retain the abstract requirement.
    pub fn implementation_limit(&self, view: &str, declared: &Effects) -> Effects {
        let mut allowed = declared.clone();
        if let Some(ceiling) = self.ceilings.get(view)
            && allowed.remove(view)
        {
            allowed.extend(ceiling.iter().cloned());
        }
        allowed
    }
}
