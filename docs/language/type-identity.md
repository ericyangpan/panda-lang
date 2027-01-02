# Type identity, aliases and constraints

`alias` names an existing type transparently. `type` introduces a distinct identity. An alias preserves constraints and construction errors. A nominal single-value constructor accepts its input by position or with the label `value:`. See [record construction](namespaces.md#construction) for named fields. See [integer refinements](refinements.md).

| Question | Example | Guarantee |
| --- | --- | --- |
| Short name for an existing type | `alias Users = Array[String]` | Identical type |
| Short name for an [interface](interfaces.md#instance-behavior) | `alias Face = Label` | Same bounds, implementations and permitted views |
| Distinct concepts with equal domains | `type UserId = Int` | Independent nominal identity |
| Allowed values | `Int[0..=255]`, `String where valid_email?(@)` | Restricted domain |

The declaration determines identity. Its right-hand side describes representation and constraints. Lossless numeric compatibility cannot erase domain identity.

```panda
alias IdNumber = Int[1..=1000000]
type UserId = IdNumber
type OrderId = IdNumber
alias CustomerId = UserId
```

Expansion of `CustomerId` stops at `UserId`. The compiler may know its representation and range. Distinct declarations in different modules remain distinct even when spelled alike.

## Construction and use

Assume `same_user?(a: UserId, b: UserId)` compares same-type values. Let `u: UserId`, `c: CustomerId`, `o: OrderId`, `n: IdNumber` and `raw: Int`.

| Expression | Proposed behavior |
| --- | --- |
| `same_user?(u, c)` | Accept the transparent alias |
| `same_user?(u, o)` | Reject and identify both declarations |
| `same_user?(u, n)`, `same_user?(u, 42)` | Require an explicit domain constructor, even for a literal |
| `same_user?(u, UserId(n))` | Accept the proven range |
| `let id = try UserId(raw)` | Validate the range and propagate `Invalid[UserId]` on failure |
| `UserId(o)` | Require an explicit mapping between nominal types |
| `u + 1` | Underlying arithmetic is unavailable by default |

The supported single-value representations are `Int` and `String`. An interval alias or a predicate adds one constraint. `where` takes a single call to a non-generic pure predicate whose candidate argument has no external label. A function can combine several tests. Unconstrained aliases can also name existing collection, enum and record types.

Nominal types can own extensions. Aliases cannot create separate overloads or method ownership. `mut UserId` cannot stand in for `mut Int`. Construction and access to representation follow [module visibility](namespaces.md#visibility-and-fields).

## Declarative validation

```panda
type Email = String where valid_email?(@)
alias ContactEmail = Email

fn parse_contact(raw: String) -> Email
  fails Invalid[Email]

  try Email(raw)
```

`@` is the candidate string. Construction has not completed. See [validation errors](validation-errors.md).

- Built-in interval proofs are limited. A general predicate takes a candidate and returns `Bool` without mutation, effects or propagated failure. No equivalence or termination proof is required.
- Validate raw input explicitly. A valid value needs no new check for copying, argument passing or aliases.
- A predicate cannot guarantee email ownership, deliverability or database uniqueness. Those checks depend on external state and require `uses`.
- Start with stable value semantics. Prevent mutable access to an underlying representation. Construct and validate a replacement before writing it. Deserializers must enforce the same invariant.

An error set such as `errors ConfigError = FileError, ParseError` preserves the underlying union and supports subset propagation. A nominal error enum requires explicit mapping. Replacing a public alias with a nominal type changes the public contract.
