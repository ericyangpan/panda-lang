//! Instantiate collection operations from the resolved element type. Both
//! declarations with an opaque T and their concrete bodies use this path.
use super::*;

impl Checker<'_, '_> {
    pub(super) fn sized_collection(
        &mut self,
        name: &Name,
        type_args: &[ast::Type],
        args: &[ast::Argument],
        hint: Option<Type>,
        site: Span,
    ) -> Result<Expr> {
        let reserve = args.len() == 1;
        for (i, arg) in args.iter().enumerate() {
            self.argument_access(arg, Access::Value, i)?;
            if reserve {
                check_argument_label(i, arg, Some("capacity"), None)?;
            } else {
                check_ordinary_label(i, arg, ["count", "initial"][i])?;
            }
        }
        let length = self.expect(&args[0].value, Int)?;
        let mut checked = match length.kind {
            Kind::Int(n) if !(0..=ir::MAX_LENGTH).contains(&n) => {
                return Err(length.span.issue(
                    Code::TYPE,
                    "collection length must be from 0 through 16777216",
                ));
            }
            Kind::Int(_) => false,
            _ => true,
        };
        let mut values = vec![length];
        let buffer = name.text == "Buffer";
        let explicit = if type_args.is_empty() {
            hint.filter(|ty| {
                if buffer {
                    ty.buffer()
                } else {
                    ty.array_element(&self.types.elements).is_some()
                }
            })
        } else if buffer && matches!(type_args, [ast::Type::Byte(_)]) {
            Some(BufferByte)
        } else {
            Some(self.types.substitute(
                &ast::Type::Applied(name.clone(), type_args.to_vec()),
                &self.substitutions,
            )?)
        };
        let ty = if reserve {
            explicit.ok_or_else(|| {
                site.issue(
                    Code::TYPE,
                    "Array capacity requires an element type or a typed context",
                )
            })?
        } else {
            let init = if let Some(t) = explicit {
                self.expect(&args[1].value, t.row_element(&self.types.elements).unwrap())?
            } else {
                self.value(&args[1].value)?
            };
            let Value(element) = init.ty else {
                return Err(init.span.issue(Code::TYPE, "expected an initial value"));
            };
            if explicit == Some(BufferByte) {
                match init.kind {
                    Kind::Int(0..=255) => {}
                    Kind::Int(_) => {
                        return Err(init.span.issue(
                            Code::TYPE,
                            "a byte buffer initializer must be from 0 through 255",
                        ));
                    }
                    _ => checked = true,
                }
            }
            if self.types.has_exclusive(element) {
                return Err(init.span.issue(
                    Code::TAKE,
                    "repeating an exclusive value would copy it, use push!(take value)",
                ));
            }
            values.push(init);
            if let Some(t) = explicit {
                t
            } else if buffer {
                self.types.buffer(element, site)?
            } else {
                self.types.array(element, site)?
            }
        };
        let result = if checked {
            self.types.outcome(ty, crate::records::BOUNDS_SET)
        } else {
            ty
        };
        Ok(Expr::new(
            site,
            Value(result),
            Kind::Call {
                target: Target::Collection(Collection::Allocate { ty, checked }),
                args: values,
                writes: vec![],
            },
        ))
    }

    /// Freeze transfers an exclusive allocation. Thawing an array preserves
    /// any other live owners. Packed bytes have no array representation.
    pub(super) fn transfer_collection(
        &mut self,
        name: &Name,
        type_args: &[ast::Type],
        arg: &ast::Argument,
        hint: Option<Type>,
        site: Span,
    ) -> Result<Expr> {
        let freeze = name.text == "Array";
        let source =
            self.argument_access(arg, if freeze { Access::Take } else { Access::Value }, 0)?;
        check_ordinary_label(0, arg, if freeze { "buffer" } else { "items" })?;
        let dest = if type_args.is_empty() {
            hint.filter(|ty| {
                if freeze {
                    ty.array_element(&self.types.elements).is_some()
                } else {
                    ty.buffer()
                }
            })
        } else {
            Some(self.types.substitute(
                &ast::Type::Applied(name.clone(), type_args.to_vec()),
                &self.substitutions,
            )?)
        };
        let value = if let Some(ty) = dest {
            if ty.byte_storage() {
                return Err(site.issue(
                    Code::TYPE,
                    "a packed byte buffer requires a length and an initial byte",
                ));
            }
            let element = ty.row_element(&self.types.elements).unwrap();
            let input = if freeze {
                self.types.buffer(element, site)?
            } else {
                self.types.array(element, site)?
            };
            self.expect(source, input)?
        } else {
            self.value(source)?
        };
        let (op, ty) = match value.ty {
            Value(t) if freeze && t.buffer() && !t.byte_storage() => {
                let item = t.row_element(&self.types.elements).unwrap();
                (Collection::Freeze, self.types.array(item, site)?)
            }
            Value(t) if !freeze && t.array_element(&self.types.elements).is_some() => {
                let item = t.array_element(&self.types.elements).unwrap();
                (Collection::Thaw, self.types.buffer(item, site)?)
            }
            _ => {
                return Err(arg.value.span.issue(
                    Code::TYPE,
                    if freeze {
                        "expected a buffer with an array-compatible element type"
                    } else {
                        "expected an array"
                    },
                ));
            }
        };
        Ok(Expr::new(
            site,
            Value(ty),
            Kind::Call {
                target: Target::Collection(op),
                args: vec![value],
                writes: vec![],
            },
        ))
    }

    pub(super) fn empty_map(&mut self, site: Span, ty: Type) -> Result<Expr> {
        let Record(id) = ty else { unreachable!() };
        let key = self.types.records[id].fields[0].ty;
        let value = self.types.records[id].fields[1].ty;
        let new = |ty, initial: Option<i64>| {
            let mut args = vec![Expr::new(
                site,
                Value(Int),
                Kind::Int(ir::MAP_CAPACITY * if initial.is_some() { 2 } else { 1 }),
            )];
            if let Some(n) = initial {
                args.push(Expr::new(site, Value(Int), Kind::Int(n)));
            }
            Expr::new(
                site,
                Value(ty),
                Kind::Call {
                    target: Target::Collection(Collection::Allocate { ty, checked: false }),
                    args,
                    writes: vec![],
                },
            )
        };
        let keys = new(key, None);
        let values = new(value, None);
        let slots = new(ArrayInt, Some(-1));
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

    pub(super) fn builtin_owner(&self, ty: Type) -> Option<&'static str> {
        Some(match ty {
            Record(id) if self.types.maps.contains_key(&id) => "Map",
            Choice(id) if self.types.choices[&id].template == crate::records::OPTION => "Option",
            Outcome(_) => "Result",
            Enum(id) => match *crate::records::BUILTIN_ERRORS.get(id)? {
                (owner, crate::json::DECODE | crate::json::ENCODE) => owner,
                _ => return None,
            },
            Text => "String",
            Graphemes => "String.Graphemes",
            Scalars => "String.Scalars",
            _ if ty.buffer() => "Buffer",
            _ if ty.view() => "View",
            _ if ty.array_element(&self.types.elements).is_some() => "Array",
            _ => return None,
        })
    }

    pub(super) fn builtin_site(&self, ty: Type, name: &Name, value: &Expr) -> Option<BuiltinSite> {
        let (caller, sites) = self.sites.as_ref()?;
        sites.builtins.as_ref()?;
        if self.library
            || self
                .types
                .source
                .generated_from
                .is_some_and(|first| *caller >= first)
        {
            return None;
        }
        let owner = self.builtin_owner(ty)?;
        let place = matches!(value.kind, Kind::Get(_));
        let writable = matches!(value.kind, Kind::Get(p) if p.immutable.is_none()
            && self.scopes.values().any(|l| l.slot == p.slot && l.mutable))
            && self.writable(value, name.span).is_ok();
        Some(BuiltinSite {
            name: name.clone(),
            caller: key(&self.types.source.functions[*caller]),
            receiver: self.types.label(ty).to_owned(),
            owner,
            writable,
            place,
            packed: ty.byte_storage(),
            // Keep the receiver site even if no predicate is applicable.
            // Otherwise completion falls back to unrelated names in scope.
            result_query: matches!(ty, Outcome(id) if {
                let outcome = &self.types.outcomes[id];
                !matches!(outcome.success, Outcome(_))
                    && !(place && outcome.scalars.iter().any(|ty| ty.exclusive()))
            }),
            owned_elements: matches!(ty, OwnedArray(_))
                || (owner == "Option" && self.types.has_exclusive(ty)),
            searchable: ty
                .array_element(&self.types.elements)
                .is_some_and(Type::supports_array_search),
        })
    }

    pub(super) fn collection_method(
        &mut self,
        ty: Type,
        name: &Name,
        range: bool,
    ) -> Result<Option<Signature>> {
        if range && name.text != "view" {
            return Ok(None);
        }
        if let Choice(id) = ty
            && self.types.choices[&id].template == crate::records::OPTION
        {
            if name.text == "value_or" && self.types.has_exclusive(ty) {
                return Err(name.span.issue(
                    Code::TAKE,
                    "value_or requires a copyable fallback, use match to transfer the buffer",
                ));
            }
            return Ok(self
                .signatures
                .get(&format!("$std.option.{}", name.text))
                .cloned());
        }
        if let Record(id) = ty
            && self.types.maps.contains_key(&id)
        {
            if !self.library
                && !matches!(
                    name.text.as_str(),
                    "length"
                        | "get"
                        | "contains?"
                        | "key_at"
                        | "value_at"
                        | "keys"
                        | "values"
                        | "set!"
                        | "replace!"
                        | "remove!"
                        | "clear!"
                        | "get_or_insert!"
                        | "merge!"
                )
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
                rules: vec![],
                param_spans: vec![],
            }));
        }
        use Access::{Mut, Value as Input};
        let Some(element) = ty.row_element(&self.types.elements) else {
            return Ok(None);
        };
        let array = ty.array_element(&self.types.elements).is_some();
        let owned = matches!(ty, OwnedArray(_));
        if owned
            && !library::owned_array_method(&name.text)
            && !(self.library && matches!(name.text.as_str(), "write_next!" | "trim_last!"))
            && (library::ARRAY_SEARCH.contains(&name.text.as_str())
                || matches!(name.text.as_str(), "get" | "view" | "fill!" | "set!")
                || self
                    .signatures
                    .contains_key(&format!("$std.array.{}", name.text)))
        {
            let reason = if name.text == "append!" {
                "append! requires a copyable element, use push!(take value) to transfer ownership"
            } else {
                "this array operation requires copyable elements"
            };
            return Err(name.span.issue(Code::TAKE, reason).with(json!({
                "constraint": "copyableElement", "requested": self.types.label(element)
            })));
        }
        let input = (ty, Input);
        let index = (Int, Input);
        let (op, params, success, checked) = match name.text.as_str() {
            "pop!" if owned => (
                Collection::PopOwned,
                vec![(ty, Mut)],
                self.types.read_option(element, name.span, false)?,
                false,
            ),
            "write_next!" if self.library && array => (
                Collection::Append,
                vec![(ty, Mut), (element, Access::Take), index],
                Unit,
                false,
            ),
            "trim_last!" if self.library && array => {
                (Collection::TrimLast, vec![(ty, Mut), index], Unit, false)
            }
            "length" => (Collection::Length, vec![input], Int, false),
            "get" => {
                let read = self.types.read_option(element, name.span, self.library)?;
                (Collection::Read, vec![input, index], read, false)
            }
            "view" => {
                let view = if ty.byte_storage() {
                    ViewByte
                } else {
                    self.types.view(element, name.span)?
                };
                if range {
                    (Collection::Slice, vec![input, index, index], view, true)
                } else {
                    (Collection::View, vec![input], view, false)
                }
            }
            "fill!" if !ty.view() && !ty.byte_storage() => (
                Collection::Fill,
                vec![(ty, Mut), (element, Input)],
                Unit,
                false,
            ),
            "set!" if !ty.view() => (
                Collection::Write,
                vec![(ty, Mut), index, (element, Input)],
                Unit,
                true,
            ),
            _ if !array => return Ok(None),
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
            rules: match op {
                Collection::Read => vec![Rule::default(), Rule::ordinary("index")],
                Collection::Write => vec![
                    Rule::default(),
                    Rule::ordinary("index"),
                    Rule::ordinary("value"),
                ],
                Collection::Fill => vec![Rule::default(), Rule::ordinary("value")],
                _ => vec![],
            },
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
