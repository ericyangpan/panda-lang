# Standard library reference

Use [explicit, file-local imports](namespaces.md#name-resolution). The compiler checks parameter labels, result handling, effects and allocation contracts. The [module inventory](programs.md#importable-modules) lists the available names. A grant applies to one invocation. All paths in the examples resolve from the process working directory.

Standard functions and methods use the [same ordered arguments](core.md#signatures-and-calls) as application code. In `clamp(value: Int, *, min: Int, max: Int)`, the `value:` label is optional and `min:` and `max:` are required. Call it as `math.clamp(score, min: 0, max: 100)`. The separator appears only in the declaration.

Run `panda capabilities --find join` to look up a standard call by name. For APIs supplied as packages, use [`panda pkg add`](../compiler/projects.md#bundled-sdk-packages) from a project root and import the package by name.

| Purpose | Offline installation | Import |
| --- | --- | --- |
| [Base64 and URL-safe Base64](../../sdk/base64/README.md) | `panda pkg add base64 --sdk` | `use base64` |
| [CSV tables](../../sdk/csv/README.md) | `panda pkg add csv --sdk` | `use csv` |
| [Hexadecimal bytes](../../sdk/hex/README.md) | `panda pkg add hex --sdk` | `use hex` |
| [URL components and queries](../../sdk/url/README.md) | `panda pkg add url --sdk` | `use url` |

## Processing orders

The [orders application](../../examples/0.12/orders/src/main.panda) reads an array of records and produces a JSON object in first customer order. It keeps exact decimal totals. The optional second argument filters the status after trimming whitespace and lowercasing ASCII letters. With no path or a single dash it reads standard input.

```sh
cd examples/0.12/orders
panda verify
panda run . --allow-read orders.json -- orders.json paid
panda run . -- - pending < orders.json
```

The first report contains `{"Ada":{"count":2,"total":50},"小熊猫":{"count":1,"total":5}}`. Changing an amount to `false` in the first input row fails with `std.json.DecodeError at $[0].amount`. See [JSON codecs](programs.md#json).

## Program inputs

Pass host options before `--` and program arguments after it. Use `panda run . -- ...` for the current project. Both the standalone native executable and `node tools/run-wasm.mjs app.wasm` support the same separator. The arguments exclude the executable path and grant options. The limit is 65,535 UTF-8 arguments and 16 MiB in total. Empty arguments, repeated arguments and leading dashes are preserved.

| Call | Returns | Required effect | Host grant and failure |
| --- | --- | --- | --- |
| `do env.args()` | `Array[String]` | `Arguments` | Only forwarded arguments. Defaults to an empty array. |
| `try do io.read_line()` | `Option[String]` | `Console` | One UTF-8 line from standard input. Fails with `InputError`. |
| `try do env.value("REGION")` | `String` | `Environment` | `--allow-env REGION`. Missing, invalid or denied values fail with `env.EnvError`. |
| `try do time.unix_millis()` | `Int` | `Clock` | `--allow-clock`. An unavailable or denied system clock fails with `time.ClockError`. |
| `try do fs.read("config.json")` | `String` | `FileSystem.Read` | `--allow-read config.json`. Invalid UTF-8 fails with `fs.FileError`. |
| `try do fs.read_bytes("input.bin")` | `Buffer[Byte]` | `FileSystem.Read` | `--allow-read input.bin`. Accepts arbitrary bytes up to 16 MiB. |
| `try do fs.size("orders.json")` | `Int` bytes | `FileSystem.Read` | `--allow-read orders.json` for that exact ordinary file. |
| `try do fs.list("data")` | `Array[String]` | `FileSystem.Read` | `--allow-list data` for that exact directory. Returns direct child names in UTF-8 byte order. |

Both metadata operations fail with `fs.FileError` when access is unavailable. Listing a directory grants no read access to its children. It accepts at most 65,535 names and 16 MiB of UTF-8 names. Supply a trusted directory. See [reading and creating files](programs.md#host-backed-standard-modules) for the separate operations and filesystem limits.

## Binary files

`try do fs.read_bytes(path)` returns a newly owned buffer for an [exactly granted ordinary file](programs.md#host-backed-standard-modules). An empty file gives a zero-length buffer. A missing grant, a final symlink, a read error or more than 16 MiB fails with `fs.FileError`. NUL, byte order marks and invalid UTF-8 are ordinary bytes. Use `fs.read(path)` when the input must be UTF-8.

Save this as `copy.panda` and run `panda run copy.panda --allow-read input.bin --allow-create copy.bin`. The output must be a new file.

```panda
use std.fs

fn main()
  fails fs.FileError
  uses FileSystem.Read, FileSystem.Write

  let data = try do fs.read_bytes("input.bin")
  try do fs.create("copy.bin", data: data.view())
```

Pass the same view to [`hex.encode`](../../sdk/hex/README.md) or [`base64.encode`](../../sdk/base64/README.md) after [adding the package](../compiler/projects.md#bundled-sdk-packages). Each encoder has its own size limit.

## Line input

Import `std.io`. Each `try do io.read_line()` returns `Some(line)` up to LF, CRLF or the end of input. The terminator is removed. A lone CR, embedded NUL and a byte order mark are data. An empty line returns `Some("")`. End of input returns `None`, including immediately after a final terminator. The program can process a complete line while its producer is still writing.

The limit is 16 MiB per line in UTF-8 bytes excluding the terminator. Invalid UTF-8, an oversized line or a read error fails with `InputError`. The host consumes an invalid or oversized line through its terminator or EOF before reporting it. The next read starts at the next line. `do read_stdin()` shares this cursor and applies its 16 MiB limit to the remaining stream. A program can keep a returned string across either kind of read.

The standalone native executable, `panda run` and the Node Wasm host flush each printed line on a terminal. With redirected output they can combine writes in a bounded buffer. They flush pending replies before requesting more bytes from standard input and before reporting a failure from `main`. A program reading several lines already in memory can therefore return their replies together. Normal exit flushes the final output. An embedding supplies its own writer.

## Optional values

These [`Option[T]` methods](../../sdk/std/option.panda) inspect only the outer variant. They require no import, have no effects or failures and permit `forbids HeapAlloc`.

| Call | `item` is `Some(value)` | `item` is `None` |
| --- | --- | --- |
| `item.some?()` | `true` | `false` |
| `item.none?()` | `false` | `true` |
| `item.value_or(fallback)` | `value` | `fallback` |

`value_or` takes one argument of type `T` with the optional label `fallback:` and returns `T`. For example, `names.first().value_or("guest")` returns the first name, including an empty string, or `"guest"` for an empty array. The receiver is evaluated first, then the fallback exactly once, even for `Some`. The fallback expression has its own effects and allocation costs. Use `match` to compute a default only on `None`.

For `let entry: Option[Option[Int]] = Some(None)`, `entry.some?()` is `true` and `entry.value_or(Some(7))` returns `None`. A missing outer value would return `Some(7)`. Arrays and maps keep their [copy-on-write semantics](../compiler/ownership.md) whichever value is selected.

## Result status

Use these predicates when only the outcome of a [fallible call](errors.md#results-as-values--implemented-subset) matters. Both return `Bool` and require no import.

| Call | `item` is `Ok(value)` | `item` is `Err(error)` |
| --- | --- | --- |
| `item.ok?()` | `true` | `false` |
| `item.err?()` | `false` | `true` |

For example, `(Int.max + 1).err?()` returns `true`. Each predicate evaluates the receiver once and handles the result locally. A copyable result remains available for a later `match` or `try`. For a stored result containing an exclusive buffer, `(take item).ok?()` consumes the binding. When the success value is itself a `Result`, use `match` or `try` on the outer layer first.

Both predicates are pure, cannot fail and permit `forbids HeapAlloc`. Evaluating the receiver keeps its own effects and allocation costs. When propagating a failed write to a borrowed buffer, use `try` or match the result directly. A Boolean test alone does not establish that the failure path left the buffer unchanged.

## Searching arrays

[Array search methods](../../sdk/std/array.panda) compare whole elements with `==`. The single argument can be positional or labeled. `starts_with?` and `ends_with?` take another array of the same element type. The other searches take one element. Supported types are `Int`, `Float`, `Decimal`, `Bool`, `String`, scalar domains and payload-free enums. String comparison uses exact UTF-8 bytes.

| Call on `let items = ["tea", "pear", "pear"]` | Result | No match |
| --- | --- | --- |
| `items.contains?("pear")` | `true` | `false` |
| `items.index_of("pear")` | `Some(1)`, the first zero-based index | `None` |
| `items.last_index_of("pear")` | `Some(2)`, the last zero-based index | `None` |
| `items.count("pear")` | `2`, the number of matching elements | `0` |
| `items.starts_with?(["tea", "pear"])` | `true` | `false` |
| `items.ends_with?(["pear", "pear"])` | `true` | `false` |

An empty prefix or suffix matches every array, including an empty array. A longer prefix or suffix never matches. Both methods compare elements in order and stop at the first mismatch.

All six methods permit `forbids HeapAlloc`. `last_index_of` searches from the end. `index_of` and `contains?` search from the beginning. These searches stop at the first match in their direction. `count(value)` compares every element. Use `length()` for the total number of elements in O(1) time.

## Slicing arrays

`try items.slice(from: start, to: end)` returns an independent `Array[T]` containing the elements from `start` up to but excluding `end`. Both indices are zero-based `Int` values. The call fails with `Bounds` unless `0 <= start <= end <= items.length()`. Equal valid endpoints give an empty array.

For `let items = ["tea", "pear", "plum"]`, `try items.slice(from: 1, to: 3)` returns `["pear", "plum"]`. Changes to either array preserve the other. A full slice shares storage until a write. A partial slice can allocate and takes O(k) time for k fixed-width elements. Use `try items.view(start..end)` for a read-only borrow.

## Inserting and removing array elements

Choose `items.append!(value)` to keep using a copyable value. Choose `items.push!(take value)` to transfer ownership. Both append one element. A transfer of a named value ends access to that binding. A temporary passed to `push!` needs the same marker.

Each call below starts with `mut items = ["tea", "pear"]`. Pass arguments by position. Indices start at zero.

| Call | Result | Updated `items` |
| --- | --- | --- |
| `items.append!("plum")` | `Unit` | `["tea", "pear", "plum"]` |
| `items.push!(take "plum")` | `Unit` | `["tea", "pear", "plum"]` |
| `try items.insert!(1, "plum")` | `Unit` | `["tea", "plum", "pear"]` |
| `try items.remove!(0)` | `"tea"` | `["pear"]` |
| `items.pop!()` | `Some("pear")` | `["tea"]` |
| `try items.truncate!(1)` | `Unit` | `["tea"]` |
| `items.clear!()` | `Unit` | `[]` |

`insert!` accepts indices from zero through `length()`, including the position after the last element. `remove!` requires an existing index. Both fail with `Bounds` and leave the array unchanged for an invalid index. `pop!` on an empty array returns `None` without writing. Popping a stored `None` returns `Some(None)`.

`truncate!(length)` keeps the first `length` elements. A negative length or one greater than `items.length()` fails with `Bounds` before any write. `clear!()` removes every element and cannot fail. Truncating to the current length and clearing an empty array both leave shared storage intact.

These methods preserve the order of the remaining elements, require a writable array and can allocate. Indexed insertion and removal can take O(n) time. On unique storage, `pop!`, `truncate!` and `clear!` preserve capacity and release the removed elements. For elements without managed fields, each takes O(1) time. When storage is shared, these three operations copy only the surviving prefix to preserve [snapshots](../compiler/ownership.md). Clearing copies no elements.

### Arrays of exclusive buffers

An `Array[Buffer[T]]` owns its elements. It supports `length()`, `push!`, `pop!`, `truncate!` and `clear!`. Reading an element with `get`, iterating the array or initializing multiple rows from one buffer would duplicate ownership. Use `pop!()` to remove an element and acquire its buffer.

```panda
fn main()
  uses Console

  mut packets: Array[Buffer[Int]] = []
  let packet = Buffer(3, 7)
  packets.push!(take packet)
  let removed = packets.pop!()
  match take removed
    Some(data) -> do print(data.length())
    None -> do print(0)
```

A fresh option can be matched directly. A stored `Option[Buffer[T]]` requires an explicit transfer. Both `packets.pop!().some?()` and `(take removed).some?()` consume their input and release any payload. Use `match` to supply a replacement buffer on `None`. The fallback for `value_or` must be copyable.

## Reordering arrays

Each example starts with `mut items = ["tea", "pear", "plum"]`.

| Call | Result | `items` after the call |
| --- | --- | --- |
| `try items.swap!(0, 1)` | `Unit` | `["pear", "tea", "plum"]` |
| `items.reverse!()` | `Unit` | `["plum", "pear", "tea"]` |
| `items.rotate!(1)` | `Unit` | `["pear", "plum", "tea"]` |
| `items.rotate!(-1)` | `Unit` | `["plum", "tea", "pear"]` |
| `items.reversed()` | `["plum", "pear", "tea"]` | `["tea", "pear", "plum"]` |

`swap!` requires two valid zero-based indices. An invalid index fails with `Bounds` before any write, even when both indices are equal. Swapping a valid index with itself and reversing an empty or single-element array perform no writes.

`rotate!(distance)` shifts elements left for positive distances and right for negative distances, wrapping around the ends. It accepts every `Int`, including `Int.min`. Empty arrays, singletons and whole turns (including zero) require no writes.

`swap!`, `reverse!` and `rotate!` require a writable array and can copy shared storage on the first write. With unique storage and fixed-width elements, all three use O(1) extra space. `swap!` takes O(1) time, while `reverse!` and `rotate!` take O(n) time. `reversed()` accepts a read-only array and returns an independent value.

## Map snapshots

Use `table.contains?(key)` to ask whether a key is present. A key associated with `None` is present. Use `table.get(key)` to read the value with one lookup.

For a [`Map[K, V]`](../../sdk/std/map.panda), `keys()` returns an `Array[K]` and `values()` returns an `Array[V]`. Both follow first insertion order. For a table that receives `"b"`, `"a"` and then a replacement for `"b"`, the first key remains `"b"` and the first value is its replacement. Take both snapshots before modifying the table to keep their positions aligned.

All three methods permit `forbids HeapAlloc`. Taking either snapshot takes O(1) time and shares the selected array. A subsequent write to the table or to a snapshot can detach the modified array. Iterating `for key in table` visits the same keys without creating a separate snapshot.

## Reading a map by position

On a `Map[K, V]`, `table.key_at(index)` returns `Option[K]` and `table.value_at(index)` returns `Option[V]`. Both take one `Int` with the optional label `index:`. Positions start at zero and follow first insertion order. For `{"b":3,"a":2}`, `key_at(0)` returns `Some("b")` and `value_at(0)` returns `Some(3)`. Replacing a value keeps its position. Removing and reinserting a key moves it to the end.

Both calls return `None` when `index < 0` or `index >= table.length()`. Reading a stored `None` returns `Some(None)`. Each call reads one entry in O(1) time, permits `forbids HeapAlloc` and preserves the result across later edits.

## Updating maps

For a mutable `Map[K, V]`, `table.get_or_insert!(key, value)` returns the stored `V`. If the key is missing, it inserts and returns the supplied value. A hit leaves the table unchanged, including when the stored value is `None`. Both arguments are evaluated before the call, even on a hit.

`table.merge!(other)` accepts another `Map[K, V]` and returns `Unit`. Values from `other` replace values for matching keys without moving them. New keys follow in the order they appear in `other`. Merging `{"a":3,"c":4}` into `{"b":1,"a":2}` gives `{"b":1,"a":3,"c":4}` in JSON. An empty source or a self-merge leaves the contents unchanged.

Both methods accept optional labels, preserve existing snapshots and can allocate. Neither declares effects or failures.

## Removing map entries

On a mutable `Map[K, V]`, `table.remove!(key)` returns the previous value as `Option[V]`. A missing key returns `None` without writing to the table. Removing a key whose stored value is `None` returns `Some(None)`. The call takes one key and has no declared failure.

Removal preserves the order of the remaining entries. If the keys are `["b", "a", "c"]`, removing `"a"` and inserting it again gives `["b", "c", "a"]`. Existing snapshots keep their original keys and values.

The [map library](../../sdk/std/map.panda) repairs the affected chain of hash slots and keeps the current capacity. Removing an entry before the last one also shifts later rows left and scans the slots once to adjust row indices. Unique storage is updated in place. A write can detach shared storage, so `remove!` cannot be used under `forbids HeapAlloc`.

`table.clear!()` removes all entries from a writable map and returns `Unit` with no declared effects or failures. Existing map, key and value snapshots keep their contents. An active loop continues in the original key order. The first insertion after a clear starts a new order.

Clearing an empty map takes O(1) time with no writes or allocations. For a nonempty map, `clear!` resets every hash slot in O(slot count) time, plus the cost of releasing unshared keys and values. Unique storage retains its capacity. Each shared key or value array is replaced with an empty array, and a shared hash index is replaced with a fresh index of the same size. No old entries or slots are copied. These replacements can allocate, so `clear!` is unavailable under `forbids HeapAlloc`.

## Ordering and deduplication

[`collections.sorted(items)`](../../sdk/std/collections.panda) returns a new array in stable order. It compares `Int` and `Decimal` numerically and `String` in UTF-8 byte order. For records, declare `extend type Entry as collections.Ordered` and implement `fn before?(left: Entry, right: Entry)`. Return true only when the left value must come first. A tie preserves input order. The compiler checks the signature and purity. The caller supplies a consistent strict ordering.

`collections.sorted?(items)` returns `Bool` using the same ordering. It returns true for empty and single-element arrays. A tie is allowed. The check stops at the first adjacent pair for which `T.before?(next, current)` is true. It reads a `View[T]` and needs no merge storage. A user comparator can allocate.

`collections.sorted` uses the same check. Ordered input returns in O(n) time without allocating merge storage. Other input uses a stable O(n log n) merge with two fixed-size buffers. The current buffer can reuse the input allocation when unique. A retained input snapshot can require a separate copy. The buffers exchange roles after each pass, then the final `Array(take current)` transfers the sorted storage. These costs exclude the user comparator.

`collections.unique(items)` preserves the first occurrence of each [eligible map key](types.md#collections-and-text). `collections.frequencies(items)` accepts the same keys and returns a `Map[T, Int]` in first occurrence order. For example, `collections.frequencies(["b", "a", "b"])` yields `"b"` with count 2, then `"a"` with count 1. Empty input yields an empty map. Counting takes one pass and stores one entry per distinct key. Each count is bounded by the array length.

`collections.unique?(items)` checks whether every key appears at most once. It returns `true` for empty and single-element arrays and stops at the first repeated key.

`collections.duplicates(items)` returns each repeated key once, in order of first appearance. For example, `collections.duplicates(["a", "b", "b", "a", "c"])` returns `["a", "b"]`. It returns an empty array when all keys are distinct. Both functions accept the same map keys as `unique` and can allocate one index entry per distinct key.

All six operations leave the input array unchanged and have no declared effects or failures. See the [record example](../../tests/fixtures/sorted.panda) and the [stock report](../../examples/0.19/stock_report/src/main.panda).

## Selecting extrema and merging sorted arrays

These functions use [`collections.Ordered`](#ordering-and-deduplication), preserve their inputs and declare no effects or failures.

`collections.min_index(items)` and `collections.max_index(items)` return the zero-based position of the minimum or maximum according to `T.before?` as `Option[Int]`. Ties select the first position. For a descending rank order, `min_index` selects the highest rank. Empty arrays return `None`. Each scan accepts an unsorted array, makes exactly `n - 1` comparisons for a nonempty input and uses constant extra space. A custom comparator can allocate.

`collections.merge_sorted(left, right)` merges two arrays already sorted by the same `T.before?`. It retains duplicates and preserves the order within each input. For tied elements, the left input comes first. The merge skips validation. Results for unsorted inputs are unspecified. It takes O(m + n) time for constant-time comparisons and can allocate the output array. If either side is empty, it returns the other array directly.

```panda
use std.collections
use std.json

fn main()
  fails json.EncodeError
  uses Console

  let values = [4, 1, 1, 4]
  do print(try json.encode(collections.min_index(values)))
  do print(try json.encode(collections.max_index(values)))
  let merged = collections.merge_sorted([1, 3, 3], [2, 3, 4])
  do print(try json.encode(merged))
```

The output is `1`, `0` and `[1,2,3,3,3,4]` on separate lines.

## Searching sorted arrays

`collections.lower_bound(items, value)` and `collections.upper_bound(items, value)` take an `Array[T]` and a `T` in that order, with `T: Ordered`. The array must already be sorted by `T.before?`, the ordering used by [`collections.sorted`](#ordering-and-deduplication). The searches skip validation. Results for unsorted input are unspecified.

Both return a zero-based insertion index as an `Int`. A tie means neither value comes before the other.

| Call | First index where | Result for `items = [1, 3, 3, 7]`, `value = 3` |
| --- | --- | --- |
| `collections.lower_bound(items, value)` | `T.before?(item, value)` is false | `1`, before the ties |
| `collections.upper_bound(items, value)` | `T.before?(value, item)` is true | `3`, after the ties |

If no index qualifies, the result is `items.length()`. Both return `0` for an empty array. When the value has no ties, the two indices agree. For example, searching the same array for `5` gives `3` in both cases.

Each binary search leaves the array unchanged, uses O(log n) comparisons and O(1) extra space, and has no declared effects or failures. The search itself allocates no heap storage. A custom `before?` can allocate, so `forbids HeapAlloc` also checks the comparator.

## Set operations

The [set functions](../../sdk/std/collections.panda) take two `Array[T]` arguments with the same [map key type](types.md#collections-and-text). Duplicate keys have no effect. Array results list qualifying left keys in first occurrence order. Union and symmetric difference then append right-only keys in their first occurrence order.

For `left = [3, 3, 2, 1]` and `right = [1, 3, 4, 1]` the results are as follows.

| Call | Keys included | Result |
| --- | --- | --- |
| `collections.union(left, right)` | Either input | `[3, 2, 1, 4]` |
| `collections.intersection(left, right)` | Both inputs | `[3, 1]` |
| `collections.difference(left, right)` | Left input only | `[2]` |
| `collections.symmetric_difference(left, right)` | Exactly one input | `[2, 4]` |

Two predicates return `Bool` without building a result array. Both skip allocation when either input is empty.

* `collections.subset?(left, right)` checks whether every left key occurs on the right. An empty left input always qualifies, as do equal sets. It indexes the right keys and stops at the first missing left key. For example, `collections.subset?([3, 3], [3])` returns `true`.
* `collections.disjoint?(left, right)` returns `true` when the arrays have no key in common, including when either input is empty. It indexes the shorter array and stops at the first match. For example, `collections.disjoint?([3, 2], [1, 3])` returns `false`.

Each operation reads each input at most once and leaves both unchanged. Union and difference track distinct keys from both arrays. Intersection tracks keys from the right array and marks each match when emitted. Symmetric difference stores one entry per distinct key in insertion order and marks each shared key once. When the inputs are disjoint, it can return the map's key array directly. These operations can allocate and have no declared effects or failures.

## Pure operations

| Function | Behavior |
| --- | --- |
| `text.trim(s)` | Remove leading and trailing Unicode whitespace. |
| `text.trim_start(s)`, `text.trim_end(s)` | Remove Unicode whitespace at the selected end only. |
| `text.blank?(s)` | True for empty strings and strings containing only Unicode `White_Space` characters. |
| `text.ascii?(s)` | True for empty strings and strings containing only U+0000 through U+007F. |
| `text.ascii_digits?(s)` | True for a nonempty string of digits `0`–`9`. |
| `text.ascii_letters?(s)` | True for a nonempty string of letters `A`–`Z` or `a`–`z`. |
| `text.ascii_alphanumeric?(s)` | True for a nonempty string containing only ASCII letters or digits, in any combination. |
| `text.lower_ascii(s)`, `text.upper_ascii(s)` | Transform ASCII letters and preserve every other code point. |
| `text.starts_with?(s, prefix)`, `text.ends_with?(s, suffix)` | Match the exact sequence. |
| `text.remove_prefix(s, prefix)`, `text.remove_suffix(s, suffix)` | Remove one exact match at the indicated end. An empty or unmatched pattern leaves `s` unchanged. |
| `text.compare(a, b)` | Return −1, 0 or 1 in UTF-8 byte order. |
| `try text.lines(s)` | Split LF and CRLF lines. A terminal line ending adds no extra empty line. |
| `try text.split(s, by: ",")` | Split on a nonempty literal and keep empty pieces. |
| `try text.join(parts, with: ",")` | Insert the separator between strings. |
| `try text.concat(a, b)` | Concatenate two strings. |
| `try text.replace(s, old, with: new)` | Replace all nonoverlapping matches from left to right. |
| `try text.replace_first(s, old, with: new)`, `try text.replace_last(s, old, with: new)` | Replace only the leftmost or rightmost match, including when matches overlap. |
| `try text.count(s, pattern)` | Count nonoverlapping occurrences of a nonempty literal from left to right. The scan permits `forbids HeapAlloc`. |
| `try text.repeat(s, times: n)` | Repeat `s` exactly `n` times. A negative count or a result larger than 16 MiB fails with `text.TextError`. Zero yields an empty string. |
| `try text.parse_decimal(s)` | Read an exact `Decimal`. Reject overflow and precision loss. |
| `try text.parse_float(s)` | Read a finite binary64 `Float`, rounding to nearest with ties to even. |
| `try text.parse_int(s)` | Parse decimal digits with an optional sign. No spaces, separators or rounding. |
| `try text.parse_int_radix(s, base: b)` | Parse an optional `+` or `-` followed by one or more ASCII digits in base 2–36. Letters are case-insensitive. Leading zeros are allowed. Spaces and separators are invalid. Parsing permits `forbids HeapAlloc`. |
| `try text.from_int_radix(n, base: b)` | Format an `Int` in base 2–36 using lowercase digits, a minus sign for negative values and no padding or prefix. For example, `try text.from_int_radix(-255, base: 16)` returns `"-ff"`. |
| `try text.from_utf8(bytes)` | Validate a `View[Byte]` and return an independent `String`. Preserve NUL, an initial byte order mark and the original normalization. Invalid UTF-8, including a slice that splits a scalar, fails with `text.TextError`. |
| `text.from_int(n)`, `text.from_float(f)`, `text.from_decimal(d)` | Format as the console does, without the newline. |
| `try time.utc(ms)` | Format signed Unix milliseconds as UTC with millisecond precision. Years outside 0000–9999 fail with `time.ClockError`. |
| `try time.parse_utc(s)` | Convert exactly the 24 ASCII bytes emitted by `time.utc` to signed Unix milliseconds (`Int`). Invalid Gregorian dates, hours outside 00–23, leap seconds, offsets and any other spelling fail with `time.ClockError`. |
| `time.year(ms)`, `time.month(ms)`, `time.day(ms)` | Read the signed year, month (1–12) and day of the month (1–31) of a UTC instant. |
| `time.leap_year?(y)` | Return whether Gregorian year `y` has February 29. |
| `try time.days_in_month(year: y, month: m)` | Return 28–31 days. An invalid month fails with `Bounds`. |
| `try time.from_date(year: y, month: m, day: d, millis_of_day: offset)` | Construct Unix milliseconds from a UTC date and a millisecond offset from midnight. Invalid components fail with `Bounds`. An out-of-range instant fails with `Overflow`. |
| `time.unix_days(ms)` | Return the UTC day number as an `Int`. Day zero is 1970-01-01. Divide Unix milliseconds by 86,400,000 and round down. |
| `time.weekday(ms)` | Return the ISO weekday of the UTC date as an `Int`, from Monday (1) through Sunday (7). |
| `time.millis_of_day(ms)` | Return the milliseconds since midnight UTC, from 0 through 86,399,999. |
| `try time.from_unix_days(days, millis_of_day: offset)` | Combine a UTC day number and an offset into Unix milliseconds. An invalid offset fails with `Bounds` before checking the result for `Overflow`. |
| `try time.add_days(ms, days)` | Shift by a signed number of 86,400,000-millisecond days. An out-of-range result fails with `Overflow`. |
| `path.name(s)`, `path.parent(s)` | Inspect the last component or parent prefix. Ignore trailing separators. |
| `path.absolute?(s)` | Check for a leading separator or an ASCII drive letter followed by a colon and a separator. |
| `try path.normalize(s)` | Reduce separators and dot components, preserving the root and unresolved relative parents. |
| `path.stem(s)`, `path.extension(s)` | Split the last component at its final non-leading dot. The stem excludes the dot and the extension. |
| `try path.with_name(s, name)` | Replace the entire file name, including any extension. |
| `try path.with_stem(s, stem)` | Replace the stem and keep the final extension and its dot, if present. |
| `try path.with_extension(s, ext)` | Replace or append the last extension, preserving the original directory prefix. An empty `ext` removes the last extension and its dot. |
| `try path.join(base, child)` | Join a nonempty relative child, using slash separators. NUL, absolute children, drive prefixes or an oversized result fail with `path.PathError`. |
| `math.min(a, b)`, `math.max(a, b)` | Choose between two integers. |
| `try math.abs(n)` | Return the integer magnitude. `Int.min` fails with `Overflow`. |
| `try math.sqrt(f)` | Return a binary64 square root. A nonfinite result fails with `NonFinite`. |

Fallible text operations report `text.TextError` for a bad argument, an integer outside the signed 64-bit range, more than 65,535 parts or a result exceeding 16 MiB of UTF-8. `text.lines` and `text.split` count the combined bytes of the returned pieces, excluding separators. `text.join` counts the inserted separators. Splitting and joining preserve embedded NULs.

The `base:` argument determines the radix. The parser treats every character after the sign as a digit. In base 16, `try text.parse_int_radix("-0b10", base: 16)` returns `-2832` because `b` represents 11. In the same base, `"0x10"` fails with `text.TextError` because `x` is outside the digit range.

All three replacement functions match exact UTF-8 sequences, including NUL, without Unicode normalization. Both `old` and `new` are literal strings, so `"$&"` inserts a dollar sign and an ampersand. An empty `old` fails with `text.TextError`. An empty `new` deletes the selected matches. If there is no match, the result is the original string. Each function can allocate and checks the 16 MiB limit on the final result.

For example, `try text.replace_first("ababa", "aba", with: "X")` returns `"Xba"`. The same call to `text.replace_last` returns `"abX"` because the rightmost match starts at the third character.

`text.blank?` and the three trim operations share the whitespace rule used by `words()`. It includes U+0085 and excludes U+FEFF. `text.blank?`, `text.ascii?` and the three [ASCII class predicates](../../sdk/std/text.panda) permit `forbids HeapAlloc`. The class predicates reject signs, whitespace, embedded NULs and non-ASCII characters anywhere in the string.

`text.remove_prefix` and `text.remove_suffix` take two `String` arguments. Both are infallible and can allocate their `String` result. They compare exact UTF-8 bytes, including NUL, without normalizing Unicode. For example, `text.remove_prefix("ababcd", "ab")` returns `"abcd"` and `text.remove_suffix("tea.tar.tar", ".tar")` returns `"tea.tar"`.

`text.trim`, `text.trim_start`, `text.trim_end`, `text.remove_prefix`, `text.remove_suffix`, `text.lower_ascii`, `text.upper_ascii`, `path.name`, `path.parent`, `path.stem` and `path.extension` return at most as many UTF-8 bytes as their first argument, even for string literals larger than 16 MiB.

### Parsing decimals and floats

Both functions take one `String` of at most 16 MiB. Use ASCII digits with an optional sign, fractional part and decimal exponent. Leading zeros and an initial `+` are valid. A decimal point requires digits on both sides. An exponent begins with `e` or `E`, an optional sign and at least one digit. The entire string must match. Spaces, separators, a trailing `d`, `NaN` and infinities fail with `text.TextError`. Both functions permit `forbids HeapAlloc`.

Use `parse_decimal` for exact quantities. It accepts `"10e-35"` because the value fits at scale 34, but `"1e-35"` fails with `text.TextError`. Zero has no sign. `parse_float` follows [binary64 literal rounding](numeric-conversions.md#compatibility-and-literals). Overflow to infinity fails with `text.TextError`. Underflow can produce signed zero.

```panda
use std.text

fn main()
  fails text.TextError
  uses Console

  do print(try text.parse_decimal("+0019.9500"))
  do print(try text.parse_float("1.5e-2"))
```

The output is `19.95` and `0.015` on separate lines.

### UTC dates and weekdays

`time.utc` and `time.parse_utc` use the proleptic Gregorian calendar, including leap year 0000. Neither needs the `Clock` grant. For example, `try time.parse_utc("1969-12-31T23:59:59.999Z")` returns `-1`. Parsing permits `forbids HeapAlloc`.

The [calendar functions](../../sdk/std/time.panda) are pure and declare `forbids HeapAlloc`. The day changes at midnight UTC regardless of the host time zone. `year`, `month`, `day`, `unix_days`, `weekday` and `millis_of_day` accept every `Int` in Unix milliseconds, including dates outside the four-digit years of `time.utc`.

`from_date` accepts signed years. Year −1 immediately precedes year 0. A year divisible by 4 is a leap year unless it is divisible by 100 and not by 400. Month and day start at 1. The offset ranges from 0 through 86,399,999. Invalid dates such as 1900-02-29 fail before the timestamp range check. Dates never roll into another month.

```panda
use std.time

fn main()
  fails Bounds, Overflow, time.ClockError
  uses Console

  let last = try time.days_in_month(year: 2000, month: 2)
  let noon = try time.from_date(year: 2000, month: 2, day: last, millis_of_day: 43200000)
  do print(try time.utc(noon))
  do print(time.day(try time.add_days(noon, 1)))
```

| Unix milliseconds | UTC date | `time.unix_days(ms)` | `time.weekday(ms)` |
| --- | --- | --- | --- |
| `-1` | Wednesday, 1969-12-31 | `-1` | `3` |
| `0` | Thursday, 1970-01-01 | `0` | `4` |
| `345599999` | Sunday, 1970-01-04 | `3` | `7` |
| `345600000` | Monday, 1970-01-05 | `4` | `1` |

Splitting with `unix_days` and `millis_of_day` and recombining with `from_unix_days` preserves every signed millisecond. Even `Int.min` round-trips, although the midnight at the start of that day is too early for `Int`. Both `from_unix_days` and `add_days` check the final instant for overflow. For example, `try time.add_days(Int.min, 106751991168)` returns `60424192`.

```panda
use std.time

fn main()
  fails Bounds, Overflow
  uses Console

  let days = time.unix_days(-1)
  let offset = time.millis_of_day(-1)
  do print(offset)
  do print(try time.from_unix_days(days, millis_of_day: offset))
  do print(try time.add_days(-1, 1))
```

Run `python3 tools/check-time.py --panda target/release/panda` to compare the embedded runner, Node and native executable with Python's `datetime` under two `TZ` settings. The [UTC check](../../tools/check-time.py) covers year boundaries and February 29 in years 0000–9999, every day of a 400-year cycle, invalid dates, malformed timestamps, and splitting and reconstructing instants near both ends of the `Int` range. Add `--smoke` to sample representative years.

### Lexical paths

`std.path` recognizes both slash and backslash on every host. Only `normalize` resolves dot components. All operations are lexical. They never inspect symlinks or access the filesystem. [File grants](programs.md#host-backed-standard-modules) still require an exact spelling.

`path.absolute?` checks only the prefix, even on malformed input. It permits `forbids HeapAlloc`. For example, `"C:logs"` is drive-relative and `"C:/logs"` is absolute. To avoid ambiguous drive syntax, `join` rejects any child beginning with an ASCII character followed by a colon. The 16 MiB join limit counts just the UTF-8 bytes of the result, including a separator when one is inserted.

```panda
use std.path

fn main()
  fails path.PathError
  uses Console

  let file = try path.join("logs", "archive/../today.txt")
  let clean = try path.normalize(file)
  do print(clean)
  do print(path.absolute?(clean))
```

This prints `logs/today.txt` followed by `false`.

`path.normalize` emits slashes, collapses repeated separators and removes trailing separators except on `/` and drive roots. It removes `.` and pairs each `..` with the nearest preceding ordinary component. Extra parents stop at the root or remain at the start of a relative path. An empty relative path becomes `.` or just the original drive prefix. A leading `./` protects a relative component that would otherwise become a drive prefix. Letter case and Unicode spelling are preserved.

Exactly two leading separators before a name introduce a UNC path. Its server and share form the root. Missing names, `.` or `..` in either position, and the `?` device prefix fail with `path.PathError`. Three or more leading separators, or a path of separators alone, give a single root. A NUL anywhere or input over 16 MiB of UTF-8 also fails with `path.PathError`.

| Call | Result |
| --- | --- |
| `try path.normalize("assets//./img/../🐼.png")` | `"assets/🐼.png"` |
| `try path.normalize("../a/../../b")` | `"../../b"` |
| `try path.normalize("C:\\x\\..\\..")` | `"C:/"` |
| `try path.normalize("C:x/../..")` | `"C:.."` |
| `try path.normalize("//server/share/../x")` | `"//server/share/x"` |
| `try path.normalize("a/../D:/logs")` | `"./D:/logs"` |

`path.stem` and `path.extension` operate on `path.name(s)`. The names `.`, `..` and `.env` are their own stems and have empty extensions. A final dot starts an empty extension, so `path.stem("a.")` returns `"a"`. For `"dir/a.tar.gz/"`, the stem is `"a.tar"` and the extension is `"gz"`.

`path.with_name`, `path.with_stem` and `path.with_extension` preserve the directory prefix exactly. Each takes two strings and can allocate its result. They fail with `path.PathError` if the original or resulting file name is empty, `.` or `..`, either argument contains NUL, the replacement contains a slash or backslash, or the result exceeds 16 MiB of UTF-8. A trailing separator leaves no file name to edit.

A replacement name or stem may contain dots but cannot be empty, `.`, `..` or start with a drive prefix such as `C:`. A replacement extension may be empty but cannot contain a dot. Removing the extension of `"..foo"` fails because it would leave `"."`.

| Call | Result |
| --- | --- |
| `try path.with_name("dir\\data//a.tar.gz", ".env")` | `"dir\\data//.env"` |
| `try path.with_stem("a.tar.gz", "b.v2")` | `"b.v2.gz"` |
| `try path.with_stem(".env", "config")` | `"config"` |
| `try path.with_stem("file.", "name")` | `"name."` |
| `try path.with_extension("dir\\data//a.tar.gz", "xz")` | `"dir\\data//a.tar.xz"` |
| `try path.with_extension(".env", "local")` | `".env.local"` |
| `try path.with_extension("a.tar.gz", "")` | `"a.tar"` |

## Integer midpoints and bounds

Both [`std.math` functions](../../sdk/std/math.panda) take and return `Int`, have no external effects and declare `forbids HeapAlloc`.

| Call | Result |
| --- | --- |
| `math.midpoint(a, b)` | The mean rounded toward negative infinity, in either argument order. It never overflows, even for `math.midpoint(Int.min, Int.max)`, which returns −1. |
| `try math.clamp(value, min: lo, max: hi)` | The nearest integer in the inclusive interval from `lo` to `hi`. Equal bounds give that bound. Reversed bounds fail with `Bounds`. |

```panda
use std.math

fn main()
  fails Bounds
  uses Console

  do print(math.midpoint(-3, 0))
  do print(try math.clamp(12, min: 0, max: 10))
```

The output is `-2` and `10` on separate lines.

## Integer signs, parity and common factors

These [`std.math` functions](../../sdk/std/math.panda) take `Int` arguments, have no external effects and declare `forbids HeapAlloc`.

| Call | Result |
| --- | --- |
| `math.sign(n)` | −1 for a negative integer, 0 for zero and 1 for a positive integer. |
| `math.even?(n)`, `math.odd?(n)` | Test whether the integer is even or odd. Zero is even. |
| `try math.gcd(a, b)` | The nonnegative greatest common divisor. Two zeros give zero. |
| `try math.lcm(a, b)` | The nonnegative least common multiple. Either input being zero gives zero. |

`gcd` and `lcm` fail with `Overflow` only when the result exceeds `Int.max`. For example, `math.gcd(Int.min, 0)` fails, while `math.gcd(Int.min, 1)` gives 1 and `math.lcm(Int.min, 0)` gives 0. Division precedes multiplication in `lcm`, so `math.lcm(Int.max, Int.max)` gives `Int.max`.

```panda
use std.math

fn main()
  fails Overflow
  uses Console

  do print(math.sign(-42))
  do print(math.even?(Int.min))
  do print(math.odd?(-3))
  do print(try math.gcd(Int.min, 6))
  do print(try math.lcm(-8, 12))
```

The output is `-1`, `true`, `true`, `2` and `24` on separate lines.

## Rounded integer quotients

Use `try math.ceil_div(count, size)` to count pages, including a partial last page. It works for `Int.max` items even when adding `size - 1` to the count would overflow. Use `try math.round_div_even(sum, count)` for the nearest integer average, choosing the even neighbor on a tie.

| Dividend | Divisor | `//` | `math.ceil_div` | `math.round_div_even` |
| --- | --- | --- | --- | --- |
| 5 | 2 | 2 | 3 | 2 |
| 7 | 2 | 3 | 4 | 4 |
| −5 | 2 | −3 | −2 | −2 |
| 7 | −2 | −4 | −3 | −4 |
| −6 | −2 | 3 | 3 | 3 |

Both [functions](../../sdk/std/math.panda) take two `Int` arguments and return an `Int` without floating-point conversion. Each declares `forbids HeapAlloc` and has no external effects. A zero divisor fails with `DivisionByZero`. Only `Int.min` divided by −1 fails with `Overflow`. Use [exact division](arithmetic.md#exact-division--accepted-design) when a fractional result must report `InexactDivision`.

```panda
use std.math

fn main()
  fails DivisionByZero, Overflow
  uses Console

  do print(try math.ceil_div(101, 25))
  do print(try math.round_div_even(5, 2))
  do print(try math.round_div_even(-7, 2))
```

The output is `5`, `2` and `-4` on separate lines.

## Integer powers

[`math.pow(base: Int, exponent: Int) -> Int`](../../sdk/std/math.panda) returns the exact integer power. It has no external effects and declares `forbids HeapAlloc`.

| Exponent | Result |
| --- | --- |
| Zero | 1 for every base, including zero. |
| Positive | The exact power, or `Overflow` if the result is outside the signed 64-bit range. |
| Negative | A base of 1 gives 1. A base of −1 gives 1 for even exponents and −1 for odd ones. Zero fails with `DivisionByZero` and every other base fails with `InexactDivision`. |

Positive powers use exponentiation by squaring. `math.pow(-2, 63)` gives `Int.min`, while `math.pow(2, 63)` fails with `Overflow`. Negative exponents follow [exact integer division](arithmetic.md#exact-division--accepted-design), even at `Int.min`.

```panda
use std.math

fn main()
  fails DivisionByZero, InexactDivision, Overflow
  uses Console

  do print(try math.pow(0, 0))
  do print(try math.pow(-2, 63))
  do print(try math.pow(-1, Int.min))
```

The output is `1`, `-9223372036854775808` and `1` on separate lines.

## Integer array reductions

The [`std.math` reductions](../../sdk/std/math.panda) read an `Array[Int]` through a read-only view. Each makes one pass in input order, uses constant extra space and declares `forbids HeapAlloc`. The input remains unchanged.

| Call | Result | Empty input |
| --- | --- | --- |
| `try math.sum(items)` | The `Int` sum, starting at zero. | `0` |
| `try math.product(items)` | The `Int` product, starting at one. | `1` |
| `math.minimum(items)` | `Some(n)` for the smallest element `n`. | `None` |
| `math.maximum(items)` | `Some(n)` for the largest element `n`. | `None` |

`sum` and `product` fail with `Overflow` on the first intermediate result outside the signed 64-bit range. For example, `math.product([Int.max, 2, 0])` fails before reaching zero. The two extrema return `Option[Int]`. For two individual integers, use `math.min(a, b)` and `math.max(a, b)`.

```panda
use std.math

fn main()
  fails Overflow
  uses Console

  let values = [3, -2, 5]
  do print(try math.sum(values))
  do print(try math.product(values))
  match math.minimum(values)
    Some(low) -> do print(low)
    None -> do print("empty")
```

The output is `6`, `-30` and `-2` on separate lines.
