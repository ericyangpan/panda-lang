# Values, bindings and calls

## Value semantics and mutation · Accepted

Panda uses static types and local inference. An ordinary binding is immutable by default. Binding a value to another name creates a logically independent value. The implementation can share storage.

```panda
original = [3, 1, 2]
mut sorted = original
sorted.sort!()
```

The values after the call are `[3, 1, 2]` and `[1, 2, 3]`. An immutable binding cannot be reassigned, have its fields changed or grant mutable access to a callee. `mut` grants permission. A compiler may suggest removing unused permissions. See [memory](memory.md) for physical copies.

## Data and behavior · Accepted

`type` declares data, `extend` attaches behavior and `fn` defines an operation. Type bodies contain no methods. Extensions add no storage. This example shows the contract of a rectangle with checked lengths.

```panda
type Rectangle
  width: Int
  height: Int

extend Rectangle
  fn area() -> Int
    fails Overflow
    try (@width * @height)

  fn square?() -> Bool
    @width == @height

  fn scale!(factor: Int)
    fails Overflow
    w = try (@width * factor)
    h = try (@height * factor)
    @width = w
    @height = h
```

`@` is the current receiver. Use `@width` for a field, `@area()` for a method and `measure(@)` to pass the receiver. Bare names never fall back to receiver fields. There is no `self` or `this` alias. `rect.width` reads a field without computation. `rect.area()` performs a call. There is no computed property syntax.

In a propagating context, the following produces areas 12 and 48.

```panda
mut rect = Rectangle(3, 4)
before = try rect.area()
try rect.scale!(2)
after = try rect.area()
```

## Call permissions · Accepted

All calls require parentheses, including zero-argument predicates and mutable methods. A free function uses function syntax. A method uses receiver syntax. There is no general uniform function call syntax that converts between them.

| Declaration | Call | Access |
| --- | --- | --- |
| `fn length(text: String) -> Int` | `length(text)` | Read the value |
| `fn swap(mut a: Int, mut b: Int)` | `swap(mut x, mut y)` | Update both arguments |
| `fn square?() -> Bool` | `rect.square?()` | Inspect the receiver |
| `fn scale!(factor: Int)` | `rect.scale!(2)` | Update the receiver |
| `fn transfer!(mut target: Account, amount: Money)` | `alice.transfer!(mut bob, amount)` | Update the receiver and a named argument |

These calls illustrate permissions. A fallible signature also requires failure handling. **`!` grants the receiver's write permission.** Ordinary mutable parameters require `mut` at the declaration and call. Assignment already expresses a write.

```panda
fn swap(mut a: Int, mut b: Int)
  previous = a
  a = b
  b = previous

mut x = 1
mut y = 2
swap(mut x, mut y)
```

Reject removing `mut` from the binding of `x` or calling `swap(x, y)`. Reject writes to `@width` and calls to `@scale!(2)` in a read-only method. Reject `area(rect)` unless a separate free function named `area` exists.

## Operators · Accepted constraints, draft syntax

An overloaded operator must be a pure computation over its operands. It may construct a new value. It cannot grant write access, introduce an external effect or alter control flow. Purity allows a failure contract.

```panda
type Vector2
  x: Int
  y: Int

extend Vector2
  fn +(other: Vector2) -> Vector2
    fails Overflow
    Vector2(try (@x + other.x), try (@y + other.y))
```

The language fixes precedence and the overloadable set. The declaration reuses parameter and return checks. Calls use infix syntax. Compound assignment reuses the operator, evaluates the target location once and checks the write-back. Derive `!=` from `==`. Assignment, short circuiting and control flow are reserved. Operator ownership must be unique and imported extensions must resolve without conflicts.

Long-term questions include scope and shadowing, method references, default arguments, visibility, extension conflicts, indexing and the overloadable set. See the [0.1 core](../compiler/wasm-mvp.md) for local binding rules and [0.2 contracts](../compiler/contracts.md) for mutable parameters and receivers.
