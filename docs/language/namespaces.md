# Modules, names and visibility

**Accepted design.** Files organize code. Modules protect boundaries. See [projects](../compiler/projects.md) for package commands and paths.

## Packages and modules

A package is a build, dependency and versioning unit with `Panda.toml` and `Panda.lock`. The target mapping is one source directory per module. The root module is `src/`. Every direct `.pnd` file contributes to that directory's declarations. Subdirectories are separate modules. No `module` or `namespace` header is required.

```text
src/
  main.pnd
  payment/
    payment.pnd
    stripe.pnd
    tests.pnd
    audit/
      entry.pnd
```

The three files in `payment/` share private declarations. `payment.audit` has no privileged access to them. Moving a declaration between those three files preserves its qualified identity. Moving it into `audit/` changes its module. An ordinary `extend` or `extend type` belongs to the defining module. An extension cannot acquire another module's private fields. The eligibility rules for cross-module interface implementations are open.

## Name resolution

**One visible name, one binding. Resolve first. Check second.** A declaration or explicit import introduces one identity. Resolve a name before considering call syntax, type compatibility or the requested contract kind. Reject ambiguous imports and shadowing of visible locals. Qualified members belong to their owners. `order.id` and `user.id` can coexist.

```panda
use std.effects
use std.restrictions
  HeapAlloc

type Clock
  ticks: Int

effects Timing = effects.Clock
```

The target supports module qualification, individual imports and indented groups. `Clock` resolves to the local record. `uses Clock` fails the kind check. `uses effects.Clock` selects the platform capability. `forbids Timing` fails because `Timing` names an effect set. The same visible name cannot denote two declarations according to context. Resolve alias members in their defining module. Imports introduce no executable initialization. Both scripts and applications use the [explicit entry contract](programs.md#entry-and-scripts).

The 0.4 checker reserves some names such as `Clock` in projects. A parser can recognize the `effects` and `restrictions` namespace segments in import paths. Imports apply to a single file. Declarations are module-wide. Re-exports and import renaming remain open.

## Visibility and fields

**Visibility and mutability are independent.** Access starts in the defining module. `pkg` extends access to the package. `pub` extends it to importers. There is no explicit `private`. An exported signature must not expose a type that its consumers cannot name. A wider field declaration cannot widen the enclosing type.

| Field | Who may read it? | Who may modify it after construction? |
| --- | --- | --- |
| `id: UserId` | Module | Nobody |
| `mut state: State` | Module | Module |
| `pkg id: UserId` | Package | Nobody |
| `pkg mut state: State` | Package | Package |
| `pub id: UserId` | Importers | Nobody |
| `pub mut state: State` | Importers | Importers |

Every write also needs a writable access path. Fields omit `let`. An immutable field stays immutable inside its own module. To expose public reads and private writes, keep the mutable field private and expose a read method.

## Construction

```panda
pub type Point
  pub init
  pub x: Int
  pub y: Int = 0

pub type User
  pub name: String
  admin: Bool

extend type User
  pub fn register(name: String) -> User
    User(name: name, admin: false)
```

- `pub type` exposes the type. Direct construction stays module-private unless the record declares `pkg init` or `pub init`. This marker has no body. A factory is an ordinary function or type method with its own visibility and contracts.
- Every visible constructor must be usable at its declared boundary. A field hidden from a caller needs a valid default there. Reject an exported constructor that requires an inaccessible field. A hidden field with a default cannot be supplied by an outside caller.
- **Defaults are values. Initialization logic belongs in functions.** Field defaults are compile-time constants. They cannot refer to other fields of the new instance or invoke runtime functions. Initialize each required field exactly once.
- Write explicit labels in declaration order, including `Point(x: x, y: y)`. `Point(x: x)` is valid with the declared default. Reject `Point(x, y)`, `Point(x:, y:)`, reversed labels and names inferred from local variables. No shorthand completion or repair is offered. The formatter preserves evaluation order.
- The one-value form `UserId(42)` or `try Email(raw)` constructs a [nominal or refined value](type-identity.md). Array literals retain brackets.
- Outside the module, `User.register(name: "Ada")` is permitted. Direct `User(...)` is inaccessible. Decoding external data must respect the same construction and validation rules.
