# Derived implementations

**Accepted design. Derive mechanics. Declare intent.** A type implements an interface only through an explicit [implementation declaration](interfaces.md). The sole body item `derive` asks the compiler to supply a complete implementation. No type acquires an interface by matching its shape.

```panda
use std.json

pub type Config
  pub init
  pub host: String
  pub port: Int = 8080

extend Config as json.Encodable
  derive

extend type Config as json.Decodable
  derive
```

Encoding is instance behavior. The required method is `fn encode() -> String` with `fails json.EncodeError`. Decoding constructs `Self` through a type-level interface with `fn decode(_ text: String) -> Self` and `fails json.DecodeError`. Each declaration stands alone. A program may implement one direction, both, or neither. A manual implementation replaces the whole corresponding body and preserves the same interface identity.

Calls through `json.encode` and generic bounds such as `T: json.Encodable` use the concrete encoder. Each record has its own [128-scalar budget](../compiler/contracts.md). Using `json.Encodable` as a value type or writing `value as json.Encodable` requires a [tagged interface value](interfaces.md#executable-instance-views). Its tag and all linked implementations, including built-in encoders, must fit in 128 scalars together.

## Type aliases

A transparent alias can use the implementations of its underlying type. In the [alias example](../../tests/fixtures/json_alias.panda), `json.decode[Item]` uses the decoder declared on `Row`. The same rule applies when a record travels through a generic collection.

Only a concrete record declaration can own a derived JSON implementation. An alias such as `alias IntPage = Page[Int]` gives the specialization a name without introducing a declaration. Both `check --json` and `verify --json` report `E0301` at the alias in the implementation header and identify the related `derive`. A [generic record](types.md#extending-a-generic-record) currently needs a separate concrete record for automatic JSON derivation.

## Field codec selection

Select the implementation by field type and direction. Resolve aliases and keep the nominal identity. A handwritten `json.Encodable` or `json.Decodable` on a nominal integer or string takes precedence over that field's scalar representation. The same rule applies inside a present optional value and across module boundaries. Validate the output of a manual encoder, propagate failure with its field path and never retry with the underlying scalar.

For example, if a `Secret` encoder emits `"masked"`, a derived record containing `pub secret: Secret` emits `{"secret":"masked"}`. A decoder that rejects the input fails the enclosing record at `$.secret`.

When a nominal scalar has no implementation for the requested direction, the existing scalar field mapping applies, including validation by the domain constructor on decode. This field mapping does not confer an interface implementation for direct calls or collection elements. See the [wire policy](programs.md#wire-policy).

## Rules for 1.0

- Recognize `derive` in the implementation body of `extend T as I` or `extend type T as I`. An empty body never requests synthesis. Reject mixed generated and handwritten members, duplicate implementations, a bare `derive` in a data declaration and a request with the wrong receiver kind.
- Resolve the exact interface identity before looking for compiler support. A user interface named `Encodable` cannot acquire the official rule. A type alias cannot declare an implementation of its own. Reject unsupported interfaces even when every field happens to match.
- No field selections, rename or skip attributes, user-defined generators or arbitrary code execution during derivation. Use a dedicated transfer type or implement the interface explicitly for custom behavior.
- Check all required fields and associated bindings. Generated operations obey ordinary visibility, construction, validation, ownership, failure, effect and resource rules. Do not hide a missing field, add a permission or bypass a refined constructor. Apply normal [PIL verification](../compiler/pil.md#verification).
- For a rejected derivation, point to the requesting declaration, the offending field or requirement and the missing contract. Preserve that origin through generated calls. Never repair a failure by changing visibility, adding `pub init` or introducing a new external representation.
- Include the resolved implementation and observable contract in the [module interface](../compiler/module-interfaces.md#one-interface-model). Consumers must see the same behavior with and without private source. A generated implementation cannot bypass duplicate checks against a handwritten one.

## JSON eligibility

**Accepted design.** Check each declared field, including ones with defaults. Ordinary visibility and the explicit implementation declaration are separate requirements. Being public alone never opts a type into JSON.

| Record | Derive encoding | Derive decoding |
| --- | --- | --- |
| All fields `pub`, all required codecs available, `pub init` | Allowed | Allowed |
| Same fields, module-only or `pkg init` constructor | Allowed | Reject |
| Any module-only or `pkg` field, even with a default | Reject | Reject |
| A public field supports encoding alone, all others support both | Allowed | Reject |

A handwritten implementation can select a public representation, use a permitted factory or translate errors. Check the handwritten body normally. Field remapping or filtering belongs there or in a separate transfer type. Never silently select fewer fields during synthesis.

## Supported cases and evidence

The [JSON contract](programs.md#json) lists supported fields and value rules. A missing field with a constant expression uses the evaluated default. A present value always goes through its codec. The [three-host tests](../../tests/console.rs) cover a public record, a manual mapping with private state, independent directions, failed validators and unsupported fields.

`panda inspect` exposes `derived: true` and ordered `wireFields` on the generated implementation. Each field contributes its name, type, access mode, visibility and default. Changing a field or default appears in `panda diff` even if the implemented interface name stays the same. [Query tests](../../tests/projects/queries.rs) check the public view, changed defaults and locations of inaccessible fields.

**Candidate extensions.** Structural equality and hashing can share one field policy. Require equal values to hash equally. Never synthesize a structural hash alongside custom equality without evidence that they agree. The exact supported interface list beyond the JSON pair is open. Ordering, debug output and general metaprogramming are outside the initial derivation scope.
