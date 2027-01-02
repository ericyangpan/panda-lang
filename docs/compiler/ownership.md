# Ownership, collections and native code

Panda extends [function contracts](contracts.md) with exclusive storage, borrowed reads and explicit ownership transfers. The same checked program can run as a Wasm module or a native executable.

```sh
panda run examples/0.3/exclusive.panda
panda run --profile memory examples/0.3/views.panda
panda build examples/0.3/views.panda --target native -o target/views
./target/views
```

## Choose a storage contract

| Type | Ordinary assignment | Permitted operations |
| --- | --- | --- |
| `Array[T]` for copyable `T` | Independent value, possibly sharing storage | Read, iterate, update a mutable value, borrow a view |
| `Array[Buffer[T]]` | Requires an explicit transfer | Read the length, push or pop one buffer, truncate or clear |
| `Buffer[T]` | Requires an explicit transfer | Read, iterate, grant one writable loan, borrow a view or transfer ownership |
| `View[T]` | A read-only borrow with the same source | Read, iterate and take smaller views |

`Array(1024, 0)` creates a growable array with 1,024 initialized elements. `Buffer(1024, 0)` has a fixed length. `Array[Int](capacity: 1024)` reserves space while keeping the length at zero. A dynamic size requires handling `Bounds`. See [construction limits](../language/types.md#collections-and-text). Exhausting host memory is a resource failure.

- `data.length()` returns `Int`.
- `data.get(i)` returns `Option[T]` for ordinary elements. Indices start at zero. Negative indices and indices at or above the length produce `None`. Use `.require(Bounds)` when absence should give a recoverable failure.
- `data.set!(i, value)` returns `Result[Unit, Bounds]`. It checks the full signed 64-bit index before modifying any element.
- `data.fill!(value)` sets every element of an ordinary array or buffer and returns `Unit`. Empty input is valid.
- `data.view()` borrows all elements. `data.view(lo..hi)` borrows the half-open range and returns `Result[View[T], Bounds]`. Valid endpoints satisfy `0 <= lo <= hi <= data.length()`.

`Bounds` is a built-in single-variant error like `Overflow`. Handle each fallible operation with [the usual result rules](../language/errors.md).

## Moving and borrowing

```panda
fn finish(take _ data: Buffer[Int]) -> Array[Int]
  Array(take data)

fn main()
  uses Console

  mut samples = Buffer(3, 0)
  samples.fill!(7)
  let values = finish(take samples)
  for n in values
    do print(n)
```

**The parameter determines the marker. The expression determines eligibility.** A consuming parameter requires `take` at both the declaration and the call. The argument may transfer a whole binding or supply an owned temporary, as in `finish(take Buffer(3, 7))`. Evaluate the temporary once. A field projection, a borrowed view and an already transferred binding cannot supply ownership. Outside a consuming argument, `take` transfers a whole binding. The caller loses access even when the callee fails. A mutable local becomes usable again after assignment of a complete replacement. Replacing just a field cannot restore a moved record. A transfer at the end of one iteration can invalidate a read in the next.

For ordinary `T`, `Buffer(array)` acquires unique storage. It can reuse a unique array. A shared array requires a copy to keep its other observers independent. `Array(take buffer)` transfers the same elements into an ordinary value. Buffers cannot be embedded in records or implicitly duplicated.

`append!(value)` stores an independent copyable value. The implementation may share storage or transfer a last use. `push!(take value)` consumes its argument even when automatic transfers are disabled. The [exclusive array example](../../tests/fixtures/owned_array.panda) transfers buffers through generic calls. Growth moves outer handles. Popping transfers one handle into `Option[Buffer[T]]` without retaining it. Truncation and clearing release the removed handles.

A `Buffer[T]` or `Array[Buffer[T]]` parameter grants read access. A `mut` parameter of either type grants an exclusive loan. Neither loan grants permission to consume or replace the caller's binding. The checker rejects overlapping writable and shared loans, including conflicts between earlier and later arguments. Iterating a buffer borrows it through the loop body. Iterating an ordinary array observes its value on loop entry. An array of buffers cannot be iterated.

A view refers to a named collection or a field of a named record. The source must remain valid and unchanged until the last read, including later arguments and loop iterations. Binding an alias or a checked slice preserves its original source. Views cannot be returned, stored in records, made mutable, consumed or borrowed from temporary collections. A view binding requires one known source. A branch that selects between different sources cannot supply that binding.

A read from a view returns an independent element value. A caller can keep that value after the last use of the view and change the original buffer. Nested strings, arrays and maps stay alive until their own last use. The [typed storage example](../../tests/fixtures/typed_storage.panda) exercises generic helpers, slices of slices and transfers of records with managed fields.

Packed `Byte` storage uses `Int` for individual reads and writes, with a checked range of 0 through 255. It has no array conversion or `fill!` operation.

## Failure atomicity

The storage contract determines how the compiler protects the caller's inputs.

| Input | Protection against a recoverable failure |
| --- | --- |
| Ordinary `mut` argument or `!` receiver | Commit the updated value on normal return, including a returned `Err`. Array storage can detach on the first write. |
| `mut data: Buffer[T]` or `mut items: Array[Buffer[T]]` | Reject paths where failure may escape after the first possible in-place write. |
| Owned local or `take` parameter | The function owns its changes and releases unreturned data on exit. |

Two calls can both answer `true` to `.err?()` and leave different state. A `fail` or propagated `try` that escapes a `fails` function preserves the original mutable inputs. Returning `Err(e)` as an ordinary `Result` commits changes, even when the function also declares `fails`. Console output and other external actions remain visible in both cases. [`panda inspect`](../tooling/agent-interface.md#semantic-queries) reports these rules for the selected declaration.

This function prepares the only fallible computations before committing either write.

```panda
fn replace(mut left: Buffer[Int], mut right: Buffer[Int], increment: Int)
  fails Bounds, Overflow

  let first = try left.get(0).require(Bounds)
  let next = try (first + increment)
  left.fill!(next)
  right.fill!(first)
```

Moving `right.fill!(first)` above the addition would permit an overflow after an in-place write. Diagnostic `E0804` identifies both sites.

A direct `try` or `match` of a fallible mutating call distinguishes the successful write from a failed call that leaves the input intact. A successful inner call still counts as a possible write if the outer function later fails. The analysis includes loop back edges and both kinds of loop exit. Handling a later error locally preserves the earlier successful change.

The same proof applies separately to every ordinary mutable parameter and receiver that contains managed data. If no write can reach an escaping failure, the callee can use the caller's reference directly. PIL records these parameters in `direct_params`. The verifier reconstructs the control flow and rejects an invalid plan. A later argument can read an earlier mutable input but cannot replace, move or modify its storage. Other observers, including ordinary value arguments, still see their own snapshots.

When a function ends with a single update to an ordinary mutable input followed by `if rejected` and a fixed `fail` tag, the compiler can choose storage separately for each path. The predicate must read an independent immutable Boolean or compare independent immutable integers. On acceptance the update can use the original value. On rejection a checked update targets a private local containing just the affected value. Its own failure wins over the later rejection. A [checked array update](../../tests/fixtures/guarded_mutation.panda) still reports an invalid index even when the new value also exceeds its limit.

The compiler can delay a plain assignment, an ordinary array fill or the bundled `Map.set!` until acceptance when its operands are simple values. For a [small fallible helper](../../tests/fixtures/deferred_store.panda), the rejecting path can use a specialization that runs the same checks and omits only the final store. Earlier failures, including arithmetic overflow, retain their priority. A predicate that reads the updated collection, a fallible store operand or an effectful call prevents this elision. The compiler checks the original ownership obligations before splitting the paths and verifies the resulting PIL again.

At a call such as `try batch(mut rows, index)`, the caller can also transfer an entire local binding for a parameter that normally needs a rollback snapshot. Success replaces the local. Failure leaves the caller immediately, so it cannot observe the old local. PIL checks the move, every later operand and the write-back on the success edge. A caller that catches the failure, a mutable parameter of the caller, or a later argument that reads the same binding still needs the old value. Other snapshots remain valid. This optimization is disabled by `--no-last-use`.

For example, a helper whose only write is `try items.set!(i, value)` needs no rollback copy. In a helper that performs two consecutive checked writes to separate arrays, the first array needs protection against failure of the second operation. The second array can use its caller's reference. This optimization does not establish `forbids HeapAlloc` because a separate observer can still require a copy.

The check is conservative. A mutable buffer argument permits a write even if a particular implementation never changes it. Storing a result before examining it can lose the correlation between the call's status and the write.

## Storage and measurement

The checked IR records copies, transfers, borrows and the managed values to release. Automatic last-use transfer is permitted when no later execution path needs the old value. An array read through a literal or local index can borrow its receiver when a later use keeps the array alive. A last read can transfer the array and release it before a returned element is changed. An [index expression that mutates the array](../../tests/fixtures/index_order.panda) still reads from the value observed before the index was evaluated. The program's validity depends only on the explicit transfer and borrow rules.

PIL records eligible read-only parameters in `shared_params`. The caller owns the input for the duration of the call. The verifier excludes moved or replaced parameters and checks that the callee leaves their storage out of its cleanup list. The optimization covers arrays and values that contain them, including the three arrays of a map.

When a helper returns one array field of a shared parameter, the returned array acquires its own reference. The other fields stay with the caller. Returning one column from a live record therefore needs one retain regardless of the number of sibling columns.

A named value such as `table` in `table.get(key)` can supply its handles directly when all later operands are constants or simple reads. A [later argument that can mutate the original](../../tests/fixtures/shared_inputs.panda) requires the earlier value to stay intact. The caller keeps that snapshot or temporary through the call and releases it on each exit, including an early failure while evaluating another argument. Returned elements own their own references. These rules apply with and without automatic last-use transfer.

Wasm uses private linear memory. Integer literals can use permanent array templates. Dynamic blocks have a 16-byte header, a reference count and contiguous rows of 64-bit slots. Storage groups managed fields at the start of each row. Only initialized rows own child handles. Copying a row retains its children and leaves nested collections shared until their own first write. Equal-sized freed blocks can be reused. A sparse write to shared storage allocates room for the initialized rows and copies only those rows. A full overwrite can allocate a replacement without copying any old elements. Shared appends detach and reserve the requested growth in one allocation. A view holds a data address and a length. It owns no elements.

`panda run --profile memory file.panda` preserves standard output and writes a JSON report to standard error on successful completion. The `memory` counters cover dynamic collection storage. `--profile memory --no-last-use` provides a comparison with automatic transfers disabled. Explicit `take` and safety checks remain in effect. See [measurements and reproduction commands](memory-report.md) for counter definitions and verified workloads.

## Host differences

| Property | WebAssembly | Native |
| --- | --- | --- |
| Build | Default, or `--target wasm` | `--target native` uses [LLVM and the host linker](../tooling/installation.md#native-build-requirements). |
| Artifact | Portable `.wasm` with `panda.print` and `_start` | Host executable, by default in `target/standalone/native/` beside the source, with the platform executable suffix |
| Execution | `panda run` uses Wasmi. The Node.js host accepts the same module. | Run the executable directly. It uses the native standard library for integer output. |
| Memory | Private linear memory, instrumentable with `--profile memory` | Reference-counted storage and host allocation. A live native view can retain its source longer than a Wasm view. |
| Limits | Wasm validation, memory and engine stack limits | Native toolchain, address space and process stack limits |

The [native backend](llvm.md) emits LLVM IR directly from verified PIL and links precompiled SDK components for the host architecture. The embedded host’s scalar layout limits also apply to the shared checker. Native executable bytes can depend on the toolchain and platform. Only run trusted programs.

## Acceptance

Run `cargo test --locked` and `cargo test --locked --release` with the [compiler build prerequisites](../tooling/installation.md#build-paths), [native build tools](../tooling/installation.md#native-build-requirements) and Node.js available. [Cross-target tests](../../tests/cli.rs) compare standard output and preserve existing artifacts on failed builds. [Ownership tests](../../tests/ownership.rs) cover transfers, conflicts, escape paths and nested recoverable failures. [Storage tests](../../tests/storage.rs) check actual copies and releases. [Robustness tests](../../tests/robustness.rs) exercise edits and deep programs.

| Diagnostic | Meaning |
| --- | --- |
| `E0801` | A binding was read after being moved |
| `E0802` | An operation conflicts with a borrow |
| `E0803` | A borrowed or exclusive value would escape its supported scope |
| `E0804` | An in-place write can precede an escaping failure |
| `E0805` | An operation lacks the required ownership transfer or requests an invalid one |
| `E0806` | A reachable operation can allocate in a function declaring `forbids HeapAlloc` |
| `E0807` | An external or published call lacks an allocation guarantee |

The allocation check uses the typed instructions before last-use and storage optimization. It follows private functions, closures and concrete generic calls, including cycles. A published function must state its guarantee at the boundary. The compiler reports a path from the restricted function to the operation, with related source locations. A concrete violation takes precedence over an unverified call.

Array construction, possible copy-on-write, map insertion, materializing a text segment for iteration and allocating conversion workspaces can all break a guarantee. Reads through a view and checked writes to an existing exclusive buffer preserve it. Counters include work outside a restricted region, such as the caller creating that buffer.

The [agent interface](../tooling/agent-interface.md) gives the location and review rules for machine-readable diagnostics.
