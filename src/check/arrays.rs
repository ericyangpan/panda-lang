//! Instantiate collection operations from the resolved element type. Both
//! declarations with an opaque T and their concrete bodies use this path.
use super::*;

impl Checker<'_, '_> {
    pub(super) fn empty_map(&mut self, site: Span, ty: Type) -> Result<Expr> {
        let Record(id) = ty else { unreachable!() };
        let key = self.types.records[id].fields[0].ty;
        let value = self.types.records[id].fields[1].ty;
        let keys = self.array_elements(site, &[], Some(key))?;
        let values = self.array_elements(site, &[], Some(value))?;
        let slots = Expr::new(site, Value(ArrayInt), Kind::Array(vec![-1; 8]));
        Ok(Expr::new(
            site,
            Value(ty),
            Kind::Call {
                target: Target::Constructor,
                args: vec![keys, values, slots],
                writes: vec![],
            },
        ))
    }

    pub(super) fn collection_method(&mut self, ty: Type, name: &Name) -> Result<Option<Signature>> {
        if let Record(id) = ty
            && self.types.maps.contains_key(&id)
        {
            if !self.library
                && !matches!(name.text.as_str(), "length" | "get" | "set!" | "replace!")
            {
                return Ok(None);
            }
            return Ok(self
                .signatures
                .get(&format!("$std.map.{}", name.text))
                .cloned());
        }
        if self.library && ty.map_key() && matches!(name.text.as_str(), "key_hash" | "same_key?") {
            let (op, n, success) = if name.text == "key_hash" {
                (Collection::KeyHash, 1, Int)
            } else {
                (Collection::KeyEqual, 2, Bool)
            };
            return Ok(Some(Signature {
                target: Target::Collection(op),
                params: vec![(ty, Access::Value); n],
                result: success,
                success,
                failures: None,
                effects: Effects::new(),
                span: None,
                labels: vec![],
                param_spans: vec![],
            }));
        }
        use Access::{Mut, Value as Input};
        let Some(element) = ty.array_element(&self.types.elements) else {
            return Ok(None);
        };
        let input = (ty, Input);
        let index = (Int, Input);
        let (op, params, success, checked) = match name.text.as_str() {
            "write_next!" if self.library => (
                Collection::Append,
                vec![(ty, Mut), (element, Input), index],
                Unit,
                false,
            ),
            "length" => (Collection::Length, vec![input], Int, false),
            "get" => {
                let read =
                    self.types
                        .instantiate(crate::records::OPTION, vec![element], name.span)?;
                (Collection::Read, vec![input, index], read, false)
            }
            "set!" => (
                Collection::Write,
                vec![(ty, Mut), index, (element, Input)],
                Unit,
                true,
            ),
            _ => {
                return Ok(self
                    .signatures
                    .get(&format!("$std.array.{}", name.text))
                    .cloned());
            }
        };
        let failures = checked.then_some(crate::records::BOUNDS_SET);
        let sig = Signature {
            target: Target::Collection(op),
            params,
            failures,
            success,
            result: failures.map_or(success, |id| self.types.outcome(success, id)),
            effects: Effects::new(),
            span: None,
            labels: vec![],
            param_spans: vec![],
        };
        sig.check_layout(self.types, name.span)?;
        Ok(Some(sig))
    }

    pub(super) fn array_elements(
        &mut self,
        span: Span,
        items: &[ast::Expr],
        hint: Option<Type>,
    ) -> Result<Expr> {
        let mut values = Vec::with_capacity(items.len());
        let mut element = hint.and_then(|t| t.array_element(&self.types.elements));
        for item in items {
            let checked = if let Some(t) = element {
                self.expect(item, t)?
            } else {
                let value = self.value(item)?;
                let Value(t) = value.ty else {
                    return Err(item
                        .span
                        .issue(Code::TYPE, "array element requires a value"));
                };
                element = Some(t);
                value
            };
            values.push(checked);
        }
        let element = element.ok_or_else(|| {
            span.issue(
                Code::TYPE,
                "Array requires a type argument or a typed context",
            )
        })?;
        let ty = self.types.array(element, span)?;
        Ok(Expr::new(
            span,
            Value(ty),
            Kind::Call {
                target: Target::Collection(Collection::Elements(element)),
                args: values,
                writes: vec![],
            },
        ))
    }
}
