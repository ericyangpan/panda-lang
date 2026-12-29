//! The compiler's private codec operations are pure and participate in the
//! same value, failure and allocation checks as user-declared functions.
use super::*;
use crate::json::{self, Lane};

pub(crate) fn lane(v: Lane) -> Type {
    match v {
        Lane::Text => Text,
        Lane::IntArray => ArrayInt,
        Lane::TextArray => ArrayText,
        Lane::Int => Int,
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
