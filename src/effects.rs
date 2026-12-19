//! Named effects are upper bounds on calls. Resolve aliases before bodies so
//! forward references, duplicates and unused cycles have consistent behavior.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Code,
    ast::{self, Name},
    diagnostic::Result,
};

pub type Effects = BTreeSet<String>;

const CAPABILITIES: &[&str] = &[
    "Console",
    "Clock",
    "FileSystem.Read",
    "FileSystem.Write",
    "Network",
];

pub fn console() -> Effects {
    Effects::from(["Console".to_owned()])
}

pub struct Aliases<'a> {
    definitions: BTreeMap<&'a str, &'a [Name]>,
    resolved: BTreeMap<String, Effects>,
}

impl<'a> Aliases<'a> {
    pub fn collect(module: &'a ast::Module) -> Result<Self> {
        let mut aliases = Self {
            definitions: BTreeMap::new(),
            resolved: BTreeMap::new(),
        };
        for (name, members) in &module.effects {
            if CAPABILITIES.contains(&name.text.as_str())
                || aliases.definitions.insert(&name.text, members).is_some()
            {
                return Err(name
                    .span
                    .issue(Code::DUPLICATE, format!("duplicate effect '{}'", name.text)));
            }
        }
        for (name, _) in &module.effects {
            aliases.resolve(name, &mut vec![])?;
        }
        Ok(aliases)
    }

    fn resolve(&mut self, name: &Name, stack: &mut Vec<String>) -> Result<Effects> {
        if CAPABILITIES.contains(&name.text.as_str()) {
            return Ok(Effects::from([name.text.clone()]));
        }
        if let Some(set) = self.resolved.get(&name.text) {
            return Ok(set.clone());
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
        for member in members {
            set.extend(self.resolve(member, stack)?);
        }
        stack.pop();
        self.resolved.insert(name.text.clone(), set.clone());
        Ok(set)
    }

    pub fn expand(&mut self, names: &[Name]) -> Result<Effects> {
        let mut set = Effects::new();
        for name in names {
            set.extend(self.resolve(name, &mut vec![])?);
        }
        Ok(set)
    }
}
