# Memory and failure atomicity

## Value semantics · Accepted

Ordinary values are logically independent. As long as an original value is observable, modifying another value must preserve the original. Copying, borrowing, moving and sharing storage must preserve program meaning.

Application code should work without explicit lifetimes or a mandatory tracing collector. Code with strict allocation, copy or layout constraints needs verifiable controls. `mut` and receiver `!` authorize changes to logical values. They make no promise about unique storage, address stability or zero allocation.

## Supported storage

The [collections and text guide](types.md#collections-and-text) lists the supported specializations, including maps, UTF-8 views and byte buffers. [Ownership and native code](../compiler/ownership.md) specifies explicit `take`, read-only `View[T]`, exclusive `Buffer[T]`, mutable arrays, last-use transfers and the checks on failure after in-place writes. [Storage measurements](../compiler/memory-report.md) cover equal workloads with different numbers of retained values. The [agent interface](../tooling/agent-interface.md) reports storage operations and measures allocations and copies by source location. The remaining designs below include future capabilities.

For a single-element write, both backends check the index before detaching shared storage. The [Wasm allocator](../../src/wasm/storage.rs) traps on a failed linear-memory growth request before writing the new block. The [native runtime](../../src/native/runtime.rs) uses host allocation and reference-counted arrays. Neither backend returns an allocation error from `set!`. The Wasm trap alone does not identify a unique cause.

## Storage roles

| Role | Ownership | Write policy |
| --- | --- | --- |
| Arrays and maps of copyable values | Independent logical values, possibly sharing a backing allocation | Preserve snapshots, detach when necessary |
| `Array[Buffer[T]]` | Exclusive ownership of its buffers | Grow by moving handles, transfer each removed buffer through `pop!` or release it on truncation |
| `Storage[T]` | Internal representation of initialized elements and spare capacity | Checked operations maintain the initialized range and release managed children |
| `Buffer[T]` | A fixed-size, exclusive owner or a loan of that owner | In-place access, no implicit duplication |
| `View[T]` | A read-only range tied to a live source | No writes, ownership transfer or escape |

`Storage[T]` names the implementation role in this document. It introduces no source type or keyword. The safe operations on collections, buffers and views are the library boundary. No application observes a reference count, pointer, unused slot or allocator identity. A unique array may transfer its storage to a buffer. A shared array must preserve any older values. A view requires a stable source until its last use. The table describes roles across element types. The supported type combinations are listed in [collections and text](types.md#collections-and-text).

## Allocation failures · Accepted direction

Implicit storage choices must preserve the declared failure set. Keeping a snapshot, borrowing a view, changing the last-use optimization or switching backends can change peak memory. None of these actions adds a recoverable failure to an ordinary value operation.

| Situation | Proposed outcome |
| --- | --- |
| Invalid index on a shared array | Report `Bounds` before attempting a copy |
| A logical request exceeds a declared size limit | Reject known invalid sizes at compile time or return an explicit size error for dynamic input |
| A request exceeds an explicit, bounded pool | Return a capacity error and preserve the pool and protected inputs |
| A fallible allocator explicitly declines a request | Return a small allocation error that needs no secondary allocation |
| Implicit allocation cannot proceed, or the host stops execution | [Runtime fault](errors.md#runtime-faults). No general cleanup or rollback guarantee |

An API that promises recovery must secure all required storage before committing observable writes. A capacity check on a shared array is insufficient. The write can still need private storage. An exclusive buffer backed by preallocated storage can instead guarantee a fixed range of writes without allocation. A reservation must state its extent, lifetime and rules for sharing. A successful reservation cannot guarantee that the host will keep the process alive.

Recoverable resource limits should be exercised with bounded pools and controlled allocation refusals. Check both sides of each limit, preserve existing values on refusal and exercise the fallback without requesting additional storage. Exercise host exhaustion separately in an isolated instance. Report a specific cause only when the runtime has evidence for it.

## Storage cost contracts

**Make semantics explicit. Make costs observable.** The [toolchain](../tooling/agent-interface.md) distinguishes possible storage operations from measured allocation and copy counts. The compiler verifies an explicit allocation bound before optional optimization.

```panda
fn write(mut _ samples: Buffer[Int], _ index: Int, _ value: Int)
  fails Bounds
  forbids HeapAlloc

  try samples.set!(index, value)
```

Use a `forbids` clause after any `fails` and `uses` clauses, starting with `HeapAlloc`. Omitting the clause gives no cost guarantee. Calls retain the ordinary `try`, `do` and mutation rules. See the [function contract model](contracts.md) for composition and propagation.

- **Scope.** From function entry through all normal and recoverable exits, including nested calls, generated storage helpers and cleanup, no operation may request a fresh heap block. A failed attempt, a temporary block and a request satisfied by the runtime's free list all count. Work evaluating arguments before entry belongs to the caller. Stack space, existing storage, reference-count updates and execution time require separate analysis.
- **Evidence.** Check before optional optimizations. Permit private helpers whose bodies prove the bound. Across an interface require a published guarantee or a verified implementation summary. Treat an unknown callback or host operation as unproven. The backend must preserve the guarantee or reject the build. Reject both a possible violation and missing evidence at a declared boundary, with distinct diagnostics and the relevant call chain.
- **Composition.** Collect possible operations from all reachable branches and callees. Reuse call graph and diagnostic infrastructure from [effect checking](effects.md). `uses` bounds permitted external interactions. `forbids` excludes selected implementation costs. Removing a published guarantee can break callers even when value types and effects are unchanged.

| Operation on existing storage | Heap request possible? | Implicit duplication of element data possible? |
| --- | --- | --- |
| Read through `View[Int]` | No | No |
| Checked write through exclusive `Buffer[Int]` | No | No |
| Single-element write to possibly shared `Array[Int]` | Yes | Yes |
| Full overwrite of a shared `Array[Int]` | Yes | No |

Defer a blanket `no_copy` guarantee. A narrower candidate, `ImplicitCopy`, would ban compiler- or runtime-inserted duplication of collection payloads, including copy-on-write detachment that preserves old elements. Copying a view descriptor, transferring storage and writing elements explicitly into an existing destination lie outside that definition. A zero `copiedBytes` counter on one run proves no such bound. A contract about a specific input may be better expressed by a borrowed view or exclusive buffer.

## Storage strategies · Draft

Prefer compiler-managed ownership and borrowing without mandatory tracing garbage collection. Reference counts, copy-on-write and allocators have runtime costs. Compare throughput, peak memory, allocation and copying against native implementations on the same workload. Measure startup and tail latency separately.

| Workload | Candidate | Constraint |
| --- | --- | --- |
| Scalars, short strings, small records | Registers, stack, inline storage | Layout and escape |
| Read-only calls | Temporary borrows | Retention, capture and suspension |
| Last use of a large value | Automatic move and reference count elimination | Later use on all paths and existing sharing |
| Multiple collection values | Reference counting with copy-on-write | First mutation after sharing can copy a full buffer |
| Nested collection update | Exclusive field or element access | Avoid repeated temporary copies triggering copy-on-write |
| Many snapshots | Chunking or persistent sharing | Contiguity, locality and interoperability |
| Chained transformations | Inlining, loop fusion and storage reuse | Layout, evaluation order, failure order and observable effects |

```panda
let original = load_data()
mut edited = original
edited.append!(item)
display(original)
```

The final line keeps the original observable. Without a subsequent use the compiler may transfer ownership. An in-place append also requires unique storage and enough capacity. Ordinary code validity cannot depend on successful optimization.

## Progressive control · Draft

| Capability | Candidate spelling | Contract |
| --- | --- | --- |
| [Independent slice](standard-library.md#slicing-arrays) | `try data.slice(from: 0, to: 100)` | May copy. Can outlive the original binding. |
| Borrowed view | `data.view(0..100)` | No element copy. Bounded by source lifetime. |
| Consumption | `compress(take data)` | Transfer the value and forbid reuse of its old binding. Storage may still be shared. |
| Exclusive contiguous buffer | `Buffer[T]` | Restrict aliases and prohibit implicit deep copies |
| Region allocation | `Arena` | Release together. Convert escaping data into independent values. |
| Low-level interoperability | [Reviewed adapters and external layouts](../compiler/module-interfaces.md#foreign-function-interfaces) | Audit pointers, deallocation and foreign calls |

A returned borrow could name its source with `from text`. It cannot refer to a local temporary buffer. Shared mutable objects, cycles, closure capture and cross-thread sharing require additional rules.

## Failure atomicity · Design and implementation

On a recoverable failure the caller must observe the original values of ordinary `mut` arguments and mutable receivers. Prefer a static check that avoids automatic whole-input snapshots. The [0.2 Wasm calling convention](../compiler/contracts.md) commits updated arguments only on success. This works for flattened values and immutable arrays. For exclusive buffers, 0.3 statically rejects a possible escaping failure after a write to a caller's input. This check covers nested calls and loop iterations. The examples below also consider larger values and future storage strategies.

```panda
extend Account
  fn withdraw!(amount: Money)
    fails InsufficientBalance

    if amount > @balance
      fail InsufficientBalance

    @balance -= amount
```

Assume validated money and an infallible final subtraction. Every failure exits before writing.

### Check boundary

- Track mutable loans and receivers separately from local drafts and completed external effects.
- Diagnose paths where failure can escape after the original becomes unrecoverable. Local writes and fully handled errors can remain legal.
- Prepare all values before committing writes. A conforming fallible call is allowed, but its successful writes must be checked against later failures.
- Keep legality independent of release optimization and inlining.

```panda
try from.withdraw!(amount: amount)
try to.deposit!(amount: amount)
```

If the second call fails on a frozen account, the outer function could debit without crediting. Guarantees on both individual calls are insufficient for the whole operation. The [transfer example](../../examples/design/transfer.panda) computes both balances before either write.

| Situation | Target behavior |
| --- | --- |
| Failure after changing multiple inputs | Preserve all protected inputs |
| Outer function handles an inner failure | Preserve outer changes completed before the inner call |
| A consumed `take` parameter | No guarantee of reversed ownership transfer |
| Files, networking, payments or shared handles | External consistency requires resource transactions |
| Crash, termination or host trap | No rollback guarantee |

Possible techniques include delayed writes, field backups, sparse undo logs, chunked storage and failure-path liveness analysis. Restoring an observable, completely overwritten input needs enough information to recover it even when ownership is unique.

Test empty input, first and last failures, two mutable arguments, loop back edges, nested recovery, shared snapshots, sparse writes and full overwrites. Report worst-case additional storage on large inputs. Diagnose unproven explicit promises of zero allocation or no buffer copying. Precise contract syntax and proof rules remain open.
