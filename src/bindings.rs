//! Lexical visibility is shared by the checker and syntax-only naming checks.
use crate::ast::{Assignment, Expr, Kind, Name};
use std::collections::HashMap;

pub(crate) struct Scopes<T>(Vec<HashMap<String, T>>);

impl<T> Default for Scopes<T> {
    fn default() -> Self {
        Self(vec![HashMap::new()])
    }
}

impl<T: Copy> Scopes<T> {
    pub fn enter(&mut self) {
        self.0.push(HashMap::new());
    }

    pub fn leave(&mut self) {
        self.0.pop();
    }

    pub fn lookup(&self, name: &Name) -> Option<T> {
        self.0.iter().rev().find_map(|s| s.get(&name.text).copied())
    }

    pub fn insert(&mut self, name: &Name, value: T) {
        self.0.last_mut().unwrap().insert(name.text.clone(), value);
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.0.iter().flat_map(HashMap::values)
    }

    // A plain assignment binds a fresh name or updates a visible one.
    // An explicit mut always declares, even when the declaration is invalid.
    pub fn declaration<'a>(&self, mode: Assignment, target: &'a Expr) -> Option<&'a Name> {
        let Kind::Name(name) = &target.kind else {
            return None;
        };
        match mode {
            Assignment::Mutable => Some(name),
            Assignment::Plain if self.lookup(name).is_none() => Some(name),
            Assignment::Plain | Assignment::Update => None,
        }
    }
}
