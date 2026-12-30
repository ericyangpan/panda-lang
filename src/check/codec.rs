//! The compiler's private codec operations are pure and participate in the
//! same value, failure and allocation checks as user-declared functions.
use super::*;
use crate::json::{self, Lane};

/// These layouts have a standard wire format in the specified direction.
/// User-defined methods retain their own semantics, even on public records.
pub(super) fn layouts(
    types: &Types,
    functions: &[ir::Function],
    specializations: &BTreeMap<usize, usize>,
) -> BTreeMap<usize, ir::JsonLayout> {
    use ir::JsonDirection::{Decode, Encode};
    let mut layouts = BTreeMap::<usize, ir::JsonLayout>::new();
    for implementation in &types.source.implementations {
        let Some(at) = implementation.derive else {
            continue;
        };
        let Some(Record(id)) = types.named(&implementation.owner.text) else {
            continue;
        };
        let direction = match implementation.interface.text.as_str() {
            crate::derive::ENCODABLE => Encode,
            crate::derive::DECODABLE => Decode,
            _ => continue,
        };
        let layout = layouts.entry(id).or_default();
        layout.directions.insert(direction);
        if direction == Decode {
            for i in 0..types.records[id].fields.len() {
                if let Some(value) = types.defaults.get(&(id, i)) {
                    layout.defaults.insert(i, value.literal(at).kind);
                }
            }
        }
    }
    for (&id, choice) in &types.choices {
        if choice.template == crate::records::OPTION {
            layouts
                .entry(id)
                .or_default()
                .directions
                .extend([Encode, Decode]);
        }
    }
    for (&id, &(key, value, _)) in &types.maps {
        if key == Text {
            let layout = layouts.entry(id).or_default();
            layout.directions.insert(Encode);
            layout.map = Some(ir::JsonMap {
                value,
                insert: None,
            });
        }
    }
    // The generic decoder already calls the bundled set! method. Keep that
    // exact specialization so the native reader never implements a hash table.
    for (&index, &declaration) in specializations {
        if types.source.functions[declaration].name.text == "$std.map.set!"
            && let Some(Record(id)) = functions[index].locals.first()
            && let Some(layout) = layouts.get_mut(id)
            && let Some(map) = &mut layout.map
        {
            map.insert = Some(index);
            layout.directions.insert(Decode);
        }
    }
    layouts
}

// Expose the host's document limits to the bundled Panda codec. These
// bindings never enter a user's prelude or require additional host calls.
pub(super) fn constant(name: &Name) -> Option<Expr> {
    let (ty, kind) = match name.text.as_str() {
        "wire_max_bytes" => (Int, Kind::Int(json::LIMIT as i64)),
        "wire_max_values" => (Int, Kind::Int(json::MAX_ITEMS as i64)),
        "EncodeError" => (lane(Lane::EncodeError), Kind::Tag(json::ENCODE)),
        _ => return None,
    };
    Some(Expr::new(name.span, Value(ty), kind))
}

pub(crate) fn lane(v: Lane) -> Type {
    match v {
        Lane::Text => Text,
        Lane::IntArray => ArrayInt,
        Lane::TextArray => ArrayText,
        Lane::Int | Lane::Index => Int,
        Lane::Float => Float,
        Lane::Decimal => Decimal,
        Lane::Unit => Unit,
        Lane::Bool => Bool,
        Lane::DecodeError => Enum(json::DECODE as usize - 1),
        Lane::EncodeError => Enum(json::ENCODE as usize - 1),
    }
}

pub(super) fn signatures(types: &mut Types, signatures: &mut Signatures) {
    if !types
        .source
        .interfaces
        .iter()
        .any(|i| i.name.text == crate::derive::ENCODABLE)
    {
        return;
    }
    for &op in json::OPS {
        let success = lane(op.output());
        let failures = op.failure().map(|tag| tag as usize - 1);
        let key = match op {
            json::Op::DecodePath => "std.json.DecodeError.path".to_owned(),
            json::Op::EncodePath => "std.json.EncodeError.path".to_owned(),
            _ => format!("$json.{op:?}"),
        };
        if matches!(op, json::Op::EncodeInt | json::Op::EncodeString) {
            let inputs = types
                .domains
                .iter()
                .enumerate()
                .filter(|(_, d)| d.base == lane(op.inputs()[0]))
                .map(|(id, d)| {
                    (
                        format!("{key}:{}", d.name),
                        Domain {
                            id,
                            text: d.base == Text,
                        },
                    )
                })
                .collect::<Vec<_>>();
            for (target, ty) in inputs {
                signatures.insert(
                    target,
                    Signature {
                        target: Target::Json(op),
                        params: vec![(ty, Access::Value)],
                        result: types.outcome(success, failures.unwrap()),
                        failures,
                        success,
                        effects: Effects::new(),
                        span: None,
                        labels: vec![],
                        param_spans: vec![],
                    },
                );
            }
        }
        signatures.insert(
            key,
            Signature {
                target: Target::Json(op),
                params: op
                    .inputs()
                    .iter()
                    .map(|&t| (lane(t), Access::Value))
                    .collect(),
                result: failures.map_or(success, |set| types.outcome(success, set)),
                failures,
                success,
                effects: Effects::new(),
                span: None,
                labels: vec![],
                param_spans: vec![],
            },
        );
    }
}

/// These names are resolved only inside the bundled library.
pub(super) fn intrinsic(name: &str) -> Option<&'static str> {
    Some(match name {
        "encode_value" => "std.json.encode",
        "decode_value" => "std.json.decode",
        "decode_items" => "$json.DecodeItems",
        "encode_items" => "$json.EncodeItems",
        "decode_keys" => "$json.DecodeKeys",
        "decode_values" => "$json.DecodeValues",
        "encode_entries" => "$json.EncodeEntries",
        "decode_index" => "$json.DecodeIndex",
        "encode_index" => "$json.EncodeIndex",
        "decode_prefix" => "$json.DecodePrefix",
        "encode_prefix" => "$json.EncodePrefix",
        "wire_string" => "$json.EncodeString",
        "wire_concat" => "$json.Concat",
        "wire_null?" => "$json.IsNull",
        "wire_budget" => "$std.json.wire_budget",
        "wire_spend" => "$std.json.wire_spend",
        _ => return None,
    })
}

/// Only the standard codecs have these conditional implementations.
/// A JSON object always has String keys. Two optional layers would give
/// the same wire representation to different values.
pub(crate) fn container(types: &Types, ty: Type) -> Option<(&'static str, Type)> {
    match ty {
        Array(id) => Some(("array", types.elements[id])),
        Record(id) => {
            let &(Text, value, _) = types.maps.get(&id)? else {
                return None;
            };
            Some(("map", value))
        }
        Choice(id) if types.choices[&id].template == crate::records::OPTION => {
            let inner = types.choices[&id].args[0];
            if matches!(inner, Choice(n) if types.choices[&n].template == crate::records::OPTION) {
                return None;
            }
            Some(("option", inner))
        }
        _ => None,
    }
}

pub(super) fn supports(types: &Types, mut ty: Type, view: &str) -> bool {
    if !matches!(view, crate::derive::ENCODABLE | crate::derive::DECODABLE) {
        return false;
    }
    while let Some((_, item)) = container(types, ty) {
        if types.associated.contains_key(&(item, view.to_owned())) {
            return true;
        }
        ty = item;
    }
    false
}

impl Checker<'_, '_> {
    /// Dispatch only after a nominal bound selected the JSON method.
    /// Ordinary methods with the same spelling keep their own identity.
    pub(super) fn codec_method(
        &mut self,
        receiver: Option<&ast::Expr>,
        name: &Name,
        args: &[Expr],
    ) -> Result<Option<Signature>> {
        let Some(view) = self
            .lifted
            .selections
            .get(&(name.span.start, name.text.clone()))
        else {
            return Ok(None);
        };
        let ty = match (view.as_str(), name.text.as_str(), receiver, args) {
            (crate::derive::ENCODABLE, "encode", Some(_), [Expr { ty: Value(t), .. }]) => *t,
            (
                crate::derive::DECODABLE,
                "decode",
                Some(ast::Expr {
                    kind: ast::Kind::Name(n),
                    ..
                }),
                [],
            ) => {
                let Some(&t) = self.substitutions.get(&n.text) else {
                    return Ok(None);
                };
                t
            }
            _ => return Ok(None),
        };
        let Some((kind, item)) = container(self.types, ty) else {
            return Ok(None);
        };
        let key = format!("$std.json.{}_{kind}", name.text);
        let mut app = self
            .application(&self.signatures[&key], None, &[], name.span)?
            .unwrap();
        app.bind_item(item);
        Ok(Some(app.finish(self, None, name.span)?))
    }
}
