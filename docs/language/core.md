# Values, bindings and calls

**Accepted design.** Examples use the target language. For the current executable subset see the [1.0 profile](../release-1.0.md) and the [migration table](core-scope.md#migration-from-04).

## Bindings and value semantics

```panda
let original = [3, 1, 2]
mut sorted = original
sorted.sort!()
```

The two values are independent. The compiler may borrow, share storage, move a last use or copy on write. `original` still denotes `[3, 1, 2]`. See [storage and ownership](memory.md).

- `let` introduces an immutable binding. `mut` introduces a mutable one. Reserve `const` for compile-time constants. There is no `var`, `let mut` or declaration suffix `!`.
- Bare assignment must resolve to an existing writable location. Reject a misspelling such as `totla = amount`. Do not silently redirect it to a similar name.
- No local declaration, parameter or pattern can shadow a still-visible binding. Sibling scopes whose bindings are disjoint can reuse a spelling. See [name resolution](namespaces.md).
- **Mutation requires permission at every level.** Require a mutable root and writable fields along a modified path. Replacing a mutable binding as a whole does not grant access to change immutable fields.

### Compile-time constants

Module constants may refer to later declarations. Local constants follow lexical scope. Reading a constant runs no initializer. The [constant evaluator](../../src/constant.rs) accepts the following forms.

| Value | Available at compile time |
| --- | --- |
| `Int` | Literals, `Int.min`, `Int.max`, checked arithmetic, `//`, `%` and numeric comparisons |
| `Float` | Literals, `+`, `-`, `*`, `/` and numeric comparisons under the ordinary floating-point rules. An exactly representable integer literal may mix with `Float`. A named `Int` needs explicit conversion, and calls are outside constant evaluation. |
| `Decimal` | Literals such as `1.25d`, exact arithmetic and numeric comparisons with `Decimal` or `Int` |
| `Bool` and `String` | Literals and equality within the same type |
| `Unit` and `Array[Int]` | `()` and integer-array literals such as `[-1, 2, Int.max]` |

Constants may reference other constants of these types. A variable, function or constructor call, cyclic reference or failed checked calculation is rejected even in an unused declaration. For example, `1.25d + 2` is valid. `1 / 2` fails exact integer division. `Some(1)`, `["text"]` and an array of named constants are outside this subset. See the [acceptance cases](../../tests/check.rs) and [execution tests](../../tests/cli.rs).

```panda
const limit = base * 2
const base = 21

fn answer() -> Int
  const result = limit - 1
  result
```

## Data and behavior

```panda
type Rectangle
  mut width: Int
  mut height: Int

extend Rectangle
  fn area() -> Int
    fails Overflow

    try (@width * @height)

  fn square?() => @width == @height

  fn scale!(*, factor: Int)
    fails Overflow

    let w = try (@width * factor)
    let h = try (@height * factor)
    @width = w
    @height = h
```

`type` defines data. `extend` defines instance behavior and adds no storage. `extend type` defines [type-level behavior](interfaces.md). `@` denotes the current instance. Write `@width`, `@area()` or `measure(@)`. A bare name never falls back to a field. There is no `self` instance alias or `prop` declaration. Field access never invokes a computed getter. Use `name.bytes().length()` for the UTF-8 byte length.

```panda
mut rect = Rectangle(width: 3, height: 4)
let before = try rect.area()
try rect.scale!(factor: 2)
let after = try rect.area()
```

In a propagating context the results are 12 and 48. Either multiplication can fail before either field changes. Removing `mut` from `rect` or from a field invalidates the corresponding write.

## Signatures and calls

**One binding model for all calls.** The declaration defines the call. Labels describe the call. Names describe the implementation. Functions and methods require parentheses. A free function uses function syntax. An instance method uses a receiver. There is no general UFCS rewrite between the two.

| Declaration fragment | Valid call | Rule |
| --- | --- | --- |
| `fn min(left: Int, right: Int) -> Int` | `min(x, y)` or `min(x, right: y)` | Ordinary parameters accept a positional value or their label. |
| `fn clamp(value: Int, *, min: Int, max: Int) -> Int` | `clamp(x, min: 0, max: 100)` | Every parameter after `*` requires a label when supplied. |
| `fn copy(*, from source: Path, to target: Path)` | `copy(from: a, to: b)` | External labels are public. Internal names are local. |
| `fn write(*, mut to target: Int)` | `write(to: mut total)` | Access precedes the external label in the declaration. |
| `fn swap(mut a: Int, mut b: Int)` | `swap(mut x, mut y)` | Both mutable loans are explicit. |
| `fn scale!(*, factor: Int)` | `rect.scale!(factor: 2)` | `!` is the receiver's `mut`. |
| `fn square?()` | `rect.square?()` | A successful predicate returns `Bool`. |

A single standalone `*` in a parameter list starts the label-required suffix. It can come first and must precede a parameter. It occupies no argument position and introduces no indentation level. Omit it when every label is optional. A parameter has its own name as its external label unless a separate label precedes the internal name. External labels must be unique. The spelling `named` is an ordinary identifier. A lone `_` cannot suppress a parameter label or skip a call argument.

**Arguments follow declaration order. Labels may skip defaults.** Bind each explicit argument once, moving forward through the signature. A positional argument fills the next ordinary parameter. A label selects the next parameter or a later one if every intervening parameter has a default. Fill any omitted suffix from defaults. Reject unknown, repeated or reversed labels, missing required values and positional arguments beyond `*`. Never reorder expressions or use their types to guess their positions. Evaluate supplied arguments from left to right. Access markers follow the selected parameter independently of labels.

### Parameter defaults

```panda
const interval = 15

fn delay(base: Int, step: Int = 1, *, timeout: Int = interval * 2) -> Int
  timeout

fn main()
  uses Console

  do print(delay(10))
  do print(delay(10, timeout: 60))
```

The calls print 30 and 60. The second call omits `step`. Removing `timeout:` would change the binding. Formatting preserves labels, argument order and the separator.

- Function parameters with defaults form a trailing suffix, including across `*`. Only read-only parameters can have defaults. A default cannot read a parameter, a receiver or a runtime binding. It uses the same checked compile-time expressions as a field default. Resolve constants at the declaration, including earlier local `const` bindings visible to a closure. Validate each default even if every caller supplies the argument. Materializing a default counts toward the caller’s cost guarantees. For example, using an array default can violate `forbids HeapAlloc` even if the callee only reads the array.
- The separator and the default answer independent questions. A parameter after `*` with a default can be omitted. Without a default it must be supplied by label. An `Option` type alone never provides a default.
- Functions, methods and closures share these rules. Interfaces preserve the external labels, label requirements, evaluated defaults, order, parameter types and access modes. An implementation can change its internal names. Public signatures expose evaluated default values so interface comparisons can report behavioral changes.
- A [record constructor](namespaces.md#construction) requires labels for every supplied field. Its visibility and field initialization checks still apply. Factories follow the function declaration. The separator never appears at a call site.

Public and private named functions declare their success type. An omitted result means `Unit`, except that `?` supplies `Bool`. A predicate can still fail or require effects. A Boolean result alone does not force a question mark. A mutating method that reports a Boolean uses `!` with `-> Bool`. Combining `!` and `?` is invalid.

## Expressions, closures and pipelines

```panda
fn positive?(n: Int) => n > 0
fn identity(n: Int) -> Int => n

let eligible = fn(n: Int) => n > minimum
let result = raw |> normalize($) |> parse(text: $)
```

- A named or anonymous `fn` may use `=>` for a single expression. An indented block yields its final expression and may also contain just one expression. [Control flow](control-flow.md) defines branch joins and loop exits.
- Anonymous functions name their parameters explicitly. Infer parameter and return types locally from the expression and contextual function type. Capture values by default. A later reassignment of `minimum` cannot change an existing capture. Other capture modes remain open.
- Each pipeline stage specifies its input with `$` exactly once, as an argument or receiver. Evaluate the input once. Keep labels, `try`, `do` and mutation markers visible. Neither a pipeline nor a closure implicitly inserts an argument. `_` has no pipeline or implicit closure parameter meaning.
- Consume every non-`Unit` result by returning, binding, passing, matching or explicitly discarding it. `discard try do send(message: text)` discards a successful payload and propagates failure. `discard` neither catches a failure nor supplies permission. A bare `_` assignment is not a discard form. See [results as values](errors.md).

The local closure subset accepts `let`, a named parameter list and an expression or indented block. Calls follow the same labels as named functions. Type checking uses the body and known signatures even if the closure is never called. Add a type when the constraints do not determine one. A closure may call a previously defined closure or be copied to another immutable local. Captures are immutable snapshots of the values actually referenced. Capturing a borrowed view, an exclusive buffer or an unhandled result is rejected. The local subset supports pure bodies and ordinary result values. Escaping closures and function-typed parameters remain outside this subset.

```panda
fn main()
  uses Console

  mut minimum = 3
  let eligible = fn(n: Int) => n > minimum
  minimum = 9
  if eligible(5)
    do print(5)
```

A pipeline may stay on one line or continue at the next indentation level. Each stage receives an immutable snapshot taken before evaluating any of that stage's explicit arguments. A stage can still pass another writable binding as `mut`.

```panda
fn keep(n: Int) -> Int => n

fn main()
  uses Console

  [2, 3, 5]
    |> $.length()
    |> keep($)
    |> do print($)
```

## Operators · Accepted constraints, draft syntax

Overloaded operators are pure computations. They can return a fresh value and declare recoverable failure. They cannot grant write access, introduce external effects, change precedence or redefine control flow. Assignment and short circuiting stay reserved. Compound assignment evaluates its target once and checks write-back. The exact operator set, declaration syntax and ownership rules remain open.
