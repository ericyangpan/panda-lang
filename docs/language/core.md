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

A module or local `const` can use integer, Boolean, string, unit and integer-array literals, another constant, or a checked integer operation or comparison on constant inputs. Module constants allow forward references. Local constants follow lexical scope. A dynamic binding, function call, cycle or arithmetic failure is rejected during checking, even for an unused declaration. Reading a module constant does not run an initializer.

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

  fn scale!(factor: Int)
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

**The declaration defines the call. Labels describe the call. Names describe the implementation.** All functions and methods require parentheses. A free function uses function syntax. An instance method uses a receiver. There is no general UFCS rewrite between the two.

| Declaration fragment | Call | Rule |
| --- | --- | --- |
| `fn resize(width: Int, height: Int)` | `resize(width: 2, height: 3)` | Parameter names supply the default labels. |
| `fn copy(from source: Path, to target: Path)` | `copy(from: a, to: b)` | External labels are public API. Internal names are local. |
| `fn min(_ a: Int, _ b: Int) -> Int` | `min(x, y)` | A separate `_` suppresses a label. `_a` is one identifier. |
| `fn write(mut to target: Int)` | `write(to: mut total)` | Access precedes the external label in the declaration. |
| `fn swap(mut a: Int, mut b: Int)` | `swap(a: mut x, b: mut y)` | Both mutable loans are explicit. |
| `fn scale!(factor: Int)` | `rect.scale!(factor: 2)` | `!` is the receiver's `mut`. |
| `fn square?()` | `rect.square?()` | A successful predicate returns `Bool`. |

Labels, their order and access modes form part of the contract. Evaluate explicit arguments left to right in declaration order. Omitted defaults preserve the relative order of supplied arguments. An interface implementation preserves external labels. Renaming its internal parameters is local. See [construction rules](namespaces.md#construction).

Public and private named functions declare their success type. An omitted result means `Unit`, except that `?` supplies `Bool`. A predicate can still fail or require effects. A Boolean result alone does not force a question mark. A mutating method that reports a Boolean uses `!` with `-> Bool`. Combining `!` and `?` is invalid.

## Expressions, closures and pipelines

```panda
fn positive?(_ n: Int) => n > 0
fn identity(_ n: Int) -> Int => n

let eligible = fn(n: Int) => n > minimum
let result = raw |> normalize($) |> parse(text: $)
```

- A single-expression body uses `=>` for named or anonymous `fn`. A block yields its final expression. [Control flow](control-flow.md) defines branch joins and loop exits.
- Anonymous functions name their parameters explicitly. Infer parameter and return types locally from the expression and contextual function type. Capture values by default. A later reassignment of `minimum` cannot change an existing capture. Other capture modes remain open.
- Each pipeline stage specifies its input with `$` exactly once, as an argument or receiver. Evaluate the input once. Keep labels, `try`, `do` and mutation markers visible. Neither a pipeline nor a closure implicitly inserts an argument. `_` has no pipeline or implicit closure parameter meaning.
- Consume every non-`Unit` result by returning, binding, passing, matching or explicitly discarding it. `discard try do send(message: text)` discards a successful payload and propagates failure. `discard` neither catches a failure nor supplies permission. A bare `_` assignment is not a discard form. See [results as values](errors.md).

The local closure subset accepts `let`, a named parameter list and an expression or indented block. Calls follow the same labels as named functions. Type checking uses the body and known signatures even if the closure is never called. Add a type when the constraints do not determine one. A closure may call a previously defined closure or be copied to another immutable local. Captures are immutable snapshots of the values actually referenced. Capturing a borrowed view, an exclusive buffer or an unhandled result is rejected. The local subset supports pure bodies and ordinary result values. Escaping closures and function-typed parameters remain outside this subset.

```panda
fn main()
  uses Console

  mut minimum = 3
  let eligible = fn(_ n: Int) => n > minimum
  minimum = 9
  if eligible(5)
    do print(5)
```

A pipeline may stay on one line or continue at the next indentation level. Each stage receives an immutable snapshot taken before evaluating any of that stage's explicit arguments. A stage can still pass another writable binding as `mut`.

```panda
fn keep(_ n: Int) -> Int => n

fn main()
  uses Console

  [2, 3, 5]
    |> $.length()
    |> keep($)
    |> do print($)
```

## Operators · Accepted constraints, draft syntax

Overloaded operators are pure computations. They can return a fresh value and declare recoverable failure. They cannot grant write access, introduce external effects, change precedence or redefine control flow. Assignment and short circuiting stay reserved. Compound assignment evaluates its target once and checks write-back. The exact operator set, declaration syntax and ownership rules remain open.
