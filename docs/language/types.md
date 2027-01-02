# Basic types

Panda uses strong static typing, local inference and ordinary value semantics. Functions may declare recoverable failures. Implicit numeric conversions must be lossless.

## Numeric defaults

`Int` is a signed 64-bit integer, independent of address width. `Float` defaults to IEEE 754 binary64. Defaults should agree across targets. Additional widths, index types and some contextual typing rules remain open.

| Example | Expected constraint |
| --- | --- |
| `let count = 42` | Use `Int` without another target. An integer literal may take a type that represents it exactly. |
| `let n = 2147483648` | Preserve all bits beyond the signed 32-bit range. |
| `let x = 9007199254740993` | The Wasm host must print this integer without an intermediate binary64 conversion. |
| `square(50000)` | A successful result of 2500000000 detects accidental 32-bit multiplication. |
| `1 + 0.5` | The integer literal can be typed as `Float`. A previously bound `Int` needs explicit conversion. |
| `5 / 2`, `0 - 1` | Distinguish exact division, signed results and explicit narrowing. |
| `Int.max + 1` | Recoverable `Overflow`. See [arithmetic](arithmetic.md). |

## Decimals

`Decimal` occupies 128 bits and supports 34 significant decimal digits. It covers every `Int` exactly. `19.99d` and `3d` denote decimal values directly. Preserve the source decimal value without first rounding through `Float`. Arithmetic returns an exact representable result or a recoverable failure. Any rounding requires an explicit request. See [exact division](arithmetic.md#exact-division--accepted-design) and [numeric conversions](numeric-conversions.md).

| Example | Behavior |
| --- | --- |
| `0.1 + 0.2` and `0.1d + 0.2d` | Binary floating-point arithmetic and an exact decimal result of `0.3d` respectively |
| `9007199254740993.0d` | Construct from the digits and decimal exponent |
| A `Decimal` price plus a `Float` rate | Reject implicit mixing. Select the target and rounding policy explicitly. |
| `5d / 2` and `1d / 3` | Exact `2.5d` and [`InexactDivision`](arithmetic.md#numeric-error-identities) for the repeating quotient |
| `1.0d` and `1.00d` | Both compare equal and print as `1` |

Rounding each of three `0.005d` amounts to two places with ties to even gives a total of zero. Rounding their sum once gives `0.02d`. Mutable global settings cannot influence rounding. Units and settlement policies belong to domain types.

A finite decimal represents a signed integer coefficient divided by 10 raised to an integer scale from 0 through 34. The magnitude of the coefficient is at most 10³⁴ − 1. Fractional trailing zeros are removed. There is a single zero. `1e-34d` and `9999999999999999999999999999999999d` are representable. `1e-35d` and `1e34d` are literal errors. Decimal output uses fixed notation.

Addition, subtraction and multiplication fail with `Overflow` outside the range or `PrecisionLoss` when an in-range result needs more digits or places. Division has its [own failure types](arithmetic.md#numeric-error-identities). `HalfEven` is the supported explicit rounding policy. The 128-bit layout belongs to the compiler and its matching runtime. Public APIs and files should use typed values or decimal text.

## Generic records

`type Entry[K, V]` declares a family of distinct nominal records. A constructor takes labeled fields in declaration order. A type argument may come from the call, its expected type or a supplied field. Inference proceeds in field order and never revises an earlier binding. A field that needs more context, such as an untyped `None`, may require explicit type arguments.

```panda
type Entry[K, V]
  key: K
  mut value: V
  count: Int = 1

fn example() -> Entry[String, Int]
  Entry(key: "ready", value: 42)
```

The checker verifies every declaration with distinct opaque parameters, then computes the field layout for each specialization. A constant default must be valid on the declaration itself. All specializations keep the original construction permissions and field access. Generic arguments must be ordinary storable values. A record cannot embed a borrowed view, an exclusive buffer or a pending result.

The [composition fixture](../../tests/fixtures/generic_records.panda) combines generic functions, a transparent alias, optional fields, arrays and maps. Use [source packages](../compiler/projects.md#source-packages) to distribute generic declarations. The portable object format supports concrete layouts only. Automatic JSON derivation requires a concrete record declaration.

### Extending a generic record

An `extend Entry[K, V]` block binds the parameters of `Entry`. `Self` denotes the whole specialized type. For an instance method, the receiver fixes `K` and `V`. Callers can supply only the method's own extra type arguments. A type-level method declared in `extend type Entry[K, V]` can infer its parameters from arguments or the expected result, including the success type of a `try` call. Supply explicit type arguments on the method when necessary. A transparent alias such as `alias Order = Entry[String, Int]` fixes both parameters even for factory calls.

See the [method fixture](../../tests/fixtures/generic_methods.panda) for receiver mutation, a factory, an additional method parameter, snapshots and rollback. A generic extension must bind exactly the declared number of record parameters. Generic implementations of interfaces are outside this profile.

## Collections and text

Use methods for collection and text access. Reject subscript reads, assignments and compound updates such as `items[i]`, `items[i] = x` and `items[i] += 1`. Array literals and type arguments retain their brackets. See [collection ownership](../compiler/ownership.md#choose-a-storage-contract) for the distinction between shared arrays, exclusive buffers and borrowed views.

| Value | Iteration | Access |
| --- | --- | --- |
| `Array[T]` for copyable `T` | Elements in order | `get(i)`, `first()`, `last()`, [`slice(from: start, to: end)`](standard-library.md#slicing-arrays), [`contains?(value)`, `index_of(value)`, `last_index_of(value)`, `count(value)`, `starts_with?(prefix)`, `ends_with?(suffix)`](standard-library.md#searching-arrays), checked `set!(i, value)` and `replace!(i, value)`, `append!(value)`, `push!(take value)`, `append_all!(items)`, [`insert!(i, value)`, `remove!(i)`, `pop!()`, `truncate!(length)`, `clear!()`](standard-library.md#inserting-and-removing-array-elements), [`swap!(i, j)`, `reverse!()`, `rotate!(distance)`, `reversed()`](standard-library.md#reordering-arrays), `fill!(value)`, `view()` and checked `view(start..end)` |
| `Array[Buffer[T]]` | No implicit element copies | [Transfer buffers](standard-library.md#arrays-of-exclusive-buffers) with `push!(take value)` and `pop!()`. Also supports `length()`, `truncate!(length)` and `clear!()`. |
| `Map[K, V]` | Keys in first insertion order | `get(key)`, [`contains?(key)`, `keys()`, `values()`](standard-library.md#map-snapshots), [`key_at(i)`, `value_at(i)`](standard-library.md#reading-a-map-by-position), `set!(key, value)`, `replace!(key, value)`, [`get_or_insert!(key, value)`, `merge!(other)`](standard-library.md#updating-maps), [`remove!(key)`, `clear!()`](standard-library.md#removing-map-entries). Replacement keeps the original position. Reinsertion after removal appends the key. |
| `Buffer[T]` | Elements in order | `get(i)`, checked `set!(i, value)`, `fill!(value)`, `view()` and checked `view(start..end)` |
| `View[T]` | Elements in order | `get(i)`, `view()` and checked `view(start..end)` |

Byte buffers store one byte per element. Reads and iteration yield an `Int` between 0 and 255. A write outside the byte range or the index range fails with `Bounds`. A `String` byte view borrows the original UTF-8 storage. A slice excludes its end position.

An array can hold ordinary values including records, enums, optional values and other collections. Use `Array[Order]()` or `let orders: Array[Order] = []` for an empty typed array. A nonempty literal takes its element type from the expected array type or its first element. A bare `[]` retains the `Array[Int]` default. An array cannot store a borrowed view. A literal such as `[take packet, Buffer(3, 0)]` transfers two buffers into one exclusive array. Such an array cannot itself be an element, a field or a map value. The [order example](../../examples/0.11/orders.panda) passes records through `Array[T]` parameters and iterates nested snapshots.

`Array[T]`, `Buffer[T]` and `View[T]` support the same ordinary element types. A fixed-size buffer grants exclusive access. `Buffer(items)` converts an array to a buffer, `Array(take buffer)` consumes that buffer, and `items.view()` borrows the elements through the last read. [Ownership rules](../compiler/ownership.md) cover generic calls and nested slices. `Byte` is a special packed unit for buffers and views. Reads produce `Option[Int]`. Packed buffers support checked `set!` and have no `fill!` or array conversion.

`Array(count, initial)` and `Buffer(count, initial)` evaluate the initializer once and fill the collection with that value. Nested values follow the usual snapshot semantics. `Array[T](capacity: count)` reserves space for at least that many elements with length zero. A declared array type can supply `T`. The labels `count:` and `initial:` are optional, as are `items:` for `Buffer(items)` and `buffer:` for `Array(take buffer)`. The reservation form requires `capacity:`. The initial size or reservation for an array or buffer must be between 0 and 16,777,216 inclusive. Byte initializers must be in 0 through 255. The checker verifies literals and rejects impossible requests. A dynamic check produces `Result` with `Bounds` on failure, for example `mut bytes = try Buffer[Byte](size, 0)`. A successful `match` arm takes ownership of the new buffer. Initial size limits are independent of available host memory.

The initial construction limit also applies to a new array of hash slots. When a map outgrows that limit, it grows its existing slot array and reindexes the keys. Existing snapshots keep their original entries.

The [Panda array library](../../sdk/std/array.panda) chooses a geometric growth target. A single append to unique storage takes amortized O(1) time for fixed-width elements. An append that also detaches a snapshot copies the initialized rows once. Appending an array to itself traverses the original elements. `first()` and `last()` return `Option[T]`. `reversed()` returns an independent array in reverse order.

[`replace!`](../../examples/0.11/exchange.panda) returns the old element and writes a replacement in one checked operation. A failed index check leaves the element and the array unchanged. Exchanging a nested collection with an empty one can make the old storage unique. The replacement is observable until the next write. A later failure caught in the same function does not undo an earlier successful exchange.

The [Panda map library](../../sdk/std/map.panda) maintains insertion order separately from its hash index. Keys can be `String`, `Int`, `Bool`, scalar domains or payload-free enums. Two values of the same payload-free enum support `==` with the same semantics as key lookup. No numeric order is implied. A generic function using `Map[K, V]` must specialize to an eligible `K`. Values have the same storage restrictions as array elements. `replace!` inserts or replaces a value and returns the previous one as `Option[V]`. See the [order index](../../examples/0.11/order_index.panda) for a map of arrays, a map of records and decimal totals.

**The view defines the unit. Length means the number of elements you iterate.** The collection contract for `length() -> Int` guarantees O(1) time, including the first call. Its result equals the number of steps in a complete traversal of the same unchanged value. An array counts elements, a map counts entries and a byte view counts bytes. Spare capacity never contributes. An empty view has length zero. A view requiring a scan exposes `count()`, which may take linear time. A lazy cache with a linear first call cannot satisfy the length guarantee.

`String` has no `length()`. Select a unit explicitly for counting and iteration. The UTF-8 byte view exposes `text.bytes().length()`. Count Unicode scalars with `text.scalars().count()` and extended grapheme clusters with `text.graphemes().count()`. Each scanned view borrows the string. Counting scans the bytes without allocating element strings. Iteration yields an owned `String` for each scalar or cluster. Grapheme boundaries use the Unicode 18 default extended grapheme rules. Identifier normalization in the [style guide](style.md) does not decide string equality.

`text.contains?(pattern)` searches for an exact sequence of UTF-8 bytes without case folding or Unicode normalization. The empty pattern matches every string. Like string equality, the operation permits `forbids HeapAlloc`. See the [streaming filter](../../examples/README.md#017-line-filter).

`text.words()` produces an `Array[String]` of maximal nonempty runs separated by the Unicode `White_Space` property. It preserves punctuation, case and the original scalar sequence. Each word occupies a separate string. See the [word counter](../../examples/README.md#07-programs).

| Text | UTF-8 bytes | Unicode scalar values | Extended grapheme clusters |
| --- | --- | --- | --- |
| `"熊猫🐼"` | 10 | 3 | 3 |
| `"é"` (U+00E9) | 2 | 1 | 1 |
| `"é"` (U+0065 and U+0301) | 3 | 2 | 1 |

## Collection access

**Collections report absence. Callers decide whether absence is failure.** For arrays, buffers and indexed views, `get(i)` returns `Some(value)` at a valid zero-based position and `None` for a negative or out-of-range index. A map returns `None` for a missing key. A stored optional value preserves both layers, so a present key containing `None` yields `Some(None)`.

```panda
let entry = users.get(id)
let user = try entry.require(UserNotFound)
let token = try tokens.get(i).require(UnexpectedEnd)
```

Use [`some?()`, `none?()` and `value_or(fallback)`](standard-library.md#optional-values) to test the outer variant or select a default. `Option.require(error)` returns the payload on `Some` and fails with the supplied error on `None`. Both `value_or` and `require` evaluate their argument even on `Some`. The caller can also handle absence with an exhaustive match. `try` alone cannot propagate an `Option`. Array writes still require a valid position and can fail with `Bounds`. Scalar and grapheme views support traversal and counting only.

## Absence

```panda
fn lookup(id: UserId) -> Option[User]
  fails DatabaseError
  uses Database.Read
```

The successful value is `Some(user)` or `None`. Database failure is separate. See [results as values](errors.md#results-as-values--implemented-subset) and [enum patterns](control-flow.md#enum-patterns). The mapping of foreign null pointers remains open. `?` already marks predicates.

[Interval refinements](refinements.md) could discharge arithmetic failures and affect [failure atomicity](memory.md). Conditions require `Bool`. Branch typing must distinguish `Unit`, paths that never return and failure unions.
