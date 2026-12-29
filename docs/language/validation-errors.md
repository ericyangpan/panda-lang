# Construction failures for refinements

**Accepted design.** The library type `Invalid[T]` means a candidate failed a constraint of `T`. The compiler checks construction and propagation using ordinary generic identity. No separate generated error name is needed per declaration.

## Constructor contracts

```panda
type Email = String where valid_email?(@)
alias ContactEmail = Email

fn parse_contact(_ raw: String) -> Email
  fails Invalid[Email]

  try Email(raw)
```

The failure type names a declared domain. Match `Err(Invalid[Email])` to distinguish a specific target, or `Err(_)` to handle every failure of the operation together. An alias and its target match the same error. `panda inspect` exposes the base type, identity policy and validator for each domain.

`where` takes a pure boolean predicate that cannot modify its input or propagate failure. A predicate can combine multiple conditions. False indicates construction failure. The standard error stores no raw input, predicate source or user-facing text.

Assume the input has the correct representation and its constraints are unproven.

| Declaration | Failure | Identity |
| --- | --- | --- |
| `type Email = String where valid_email?(@)` | `Invalid[Email]` | Follows the target |
| `alias ContactEmail = Email` | `Invalid[ContactEmail]` | Same as `Invalid[Email]` |
| `type LoginName = String where valid_email?(@)` | `Invalid[LoginName]` | Distinct despite the shared predicate |
| `alias Pixel = Int[0..=255]` | `Invalid[Pixel]` | Same as `Invalid[Int[0..=255]]` |
| `type Channel = Pixel` | `Invalid[Channel]` | Distinct from `Invalid[Pixel]` |

Copying, passing or aliasing a valid value needs no further checks. Deserialization must enforce the invariant. Mutable access to the underlying value cannot bypass it. [Integer refinements](refinements.md) describe proven construction.

## Domain errors

`Invalid[Email]` only records that validation failed. To distinguish an empty input from bad formatting, declare an ordinary domain contract.

```panda
type ContactError
  Empty
  InvalidFormat

fn parse_email(_ raw: String) -> Email
  fails ContactError

  if raw == ""
    fail Empty

  match Email(raw)
    Ok(email) -> email
    Err(_)    -> fail InvalidFormat
```

Assume empty strings are invalid and all remaining failures indicate incorrect format. Validate nonempty input once. When a form contains two email fields, the call site supplies the field identity. A boolean predicate alone cannot explain the failure more precisely.

| Case | Outcome |
| --- | --- |
| Propagate `try ContactEmail(raw)` under `fails Invalid[Email]` | Accept |
| Propagate `try LoginName(raw)` there | Diagnose missing `Invalid[LoginName]` |
| `p: Pixel = 256` | Compile-time literal error |
| Runtime `raw: Int` equals 256 in `Pixel(raw)` | Matchable `Invalid[Pixel]` |
| Addition overflows before construction | [Overflow](arithmetic.md) precedes interval validation |

See [type identity](type-identity.md) and [propagation](errors.md).
