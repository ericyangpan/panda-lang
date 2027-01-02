# Modules, names and visibility

**Accepted design.** Files organize code. Modules protect boundaries. See [projects](../compiler/projects.md) for package commands and paths.

## Packages and modules

A package is a build, dependency and versioning unit with `Panda.toml` and `Panda.lock`. The target mapping is one source directory per module. The root module is `src/`. Every direct `.panda` file contributes to that directory's declarations. Subdirectories are separate modules. No `module` or `namespace` header is required.

```text
src/
  main.panda
  payment/
    payment.panda
    stripe.panda
    tests.panda
    audit/
      entry.panda
```

The three files in `payment/` share private declarations. `payment.audit` has no privileged access to them. Moving a declaration between those three files preserves its qualified identity. Moving it into `audit/` changes its module. An ordinary `extend` or `extend type` belongs to the defining module. An extension cannot acquire another module's private fields. The eligibility rules for cross-module interface implementations are open.

## Name resolution

**One visible name, one binding. Resolve first. Check second.** A declaration or explicit import introduces one identity. Resolve a name before considering call syntax, type compatibility or the requested contract kind. Reject ambiguous imports and shadowing of visible locals. Qualified members belong to their owners. `order.id` and `user.id` can coexist.

Fields and ordinary instance methods share a namespace on the same record. A field `count` and an instance method `count()` on `Meter` conflict even if one is private, unused or in a different file. Panda 0.25.3 reports `E0202` at the method and points to the field. Choose a distinct name for the operation, such as `total()`, or remove a redundant method. Renaming a public field may also change construction and JSON keys.

The type itself and an explicit interface view select different declarations. A field `meter.count` can coexist with a type method `Meter.count()` and an interface implementation accessed as `(meter as Counter).count()`. Parentheses alone cannot select a different declaration on the same receiver.

```panda
use std.fs
  FileError
  read

effects Storage = FileSystem.Read

fn load() -> String
  fails FileError
  uses Storage

  try do read("config.json")
```

A file can import a module, a member or an indented group. In this example `read` and `FileError` enter the file's scope. A local `let read = 1` would hide the import and is rejected. With `use std.fs` instead, the call becomes `fs.read("config.json")` and the distinct local name `read` is available. Imports have no side effects. All module declarations are visible to sibling files, while imports affect only their own file. Re-exports and import renaming are outside 1.0.

Enum variants have the visibility of their type. Given an enum `Entry` with variants `Found` and `Empty`, `use data` makes `data.Entry`, `data.Found(value)` and `data.Empty` available. Expressions and match patterns use the same qualified names. Another module may supply its own `Empty` under a different prefix. Importing `use data.Entry` brings `Entry`, `Found` and `Empty` into the file's scope as bare names.

The [prelude](programs.md#standard-library) supplies primitive contracts directly, including `Clock`, `Network`, `FileSystem.Read` and `HeapAlloc`. A script and a package reject the same conflicts, even in a file without imports. Neither `type Network` nor `let print = 5` can hide a preloaded name. A field `page.print` is qualified by its owner and remains independent. See the [script](../../tests/check.rs) and [module](../../tests/projects/modules.rs) checks.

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
- Use the [call binding rules](core.md#signatures-and-calls) with every visible field in the label-required region. Write explicit labels in declaration order, including `Point(x: x, y: y)`. `Point(x: x)` is valid with the declared default. Reject `Point(x, y)`, `Point(x:, y:)`, reversed labels and names inferred from local variables. No shorthand completion or repair is offered. The formatter preserves evaluation order.
- The one-value form `UserId(42)` or `try Email(raw)` constructs a [nominal or refined value](type-identity.md). Array literals retain brackets.
- Outside the module, `User.register(name: "Ada")` is permitted. Direct `User(...)` is inaccessible. Decoding external data must respect the same construction and validation rules.
