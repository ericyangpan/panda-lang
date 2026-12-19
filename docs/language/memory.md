# Memory and failure atomicity

## Value semantics · Accepted

Ordinary values are logically independent. As long as an original value is observable, modifying another value must preserve the original. Copying, borrowing, moving and sharing storage must preserve program meaning.

Application code should work without explicit lifetimes. Code with strict allocation, copy or layout constraints needs verifiable controls. `mut` and receiver `!` authorize changes to logical values. They make no promise about unique storage, address stability or zero allocation.

## Current implementation · 0.4

[Ownership and native code](../compiler/ownership.md) specifies explicit `take`, read-only `View[Int]`, exclusive `Buffer[Int]`, mutable arrays, last-use transfers and the checks on failure after in-place writes. [Storage measurements](../compiler/memory-report.md) cover equal workloads with different numbers of retained values. The [agent interface](../tooling/agent-interface.md) reports storage operations and measures allocations and copies by source location. The remaining designs below include future capabilities.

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
original = load_data()
mut edited = original
edited.append!(item)
display(original)
```

The final line keeps the original observable. Without a subsequent use the compiler may transfer ownership. An in-place append also requires unique storage and enough capacity. Ordinary code validity cannot depend on successful optimization.

## Progressive control · Draft

| Capability | Candidate spelling | Contract |
| --- | --- | --- |
| Independent slice | `data.slice(0..100)` | May copy. Can outlive the original binding. |
| Borrowed view | `data.view(0..100)` | No element copy. Bounded by source lifetime. |
| Consumption | `compress(take data)` | Transfer the value and forbid reuse of its old binding. Storage may still be shared. |
| Exclusive contiguous buffer | `Buffer[T]` | Restrict aliases and prohibit implicit deep copies |
| Region allocation | `Arena` | Release together. Convert escaping data into independent values. |
| Low-level interoperability | Explicit allocators, layout and `unsafe` boundaries | Audit pointers, deallocation and foreign calls |

A returned borrow could name its source with `from text`. It cannot refer to a local temporary buffer. Shared mutable objects, cycles, closure capture and cross-thread sharing require additional rules.

## Failure atomicity · Design and implementation

On a recoverable failure the caller should observe the original values of ordinary `mut` arguments and mutable receivers. Prefer a static check that avoids automatic whole-input snapshots. The [0.2 Wasm calling convention](../compiler/contracts.md) commits updated arguments only on success. This works for flattened values and immutable arrays. For exclusive buffers, 0.3 statically rejects a possible escaping failure after a write to a caller's input. This check covers nested calls and loop iterations. The examples below also consider larger values and future storage strategies.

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
try from.withdraw!(amount)
try to.deposit!(amount)
```

If the second call fails on a frozen account, the outer function could debit without crediting. Guarantees on both individual calls are insufficient for the whole operation. The [transfer example](../../examples/design/transfer.panda) computes both balances before either write.

| Situation | Target behavior |
| --- | --- |
| Failure after changing multiple inputs | Preserve all protected inputs |
| Outer function handles an inner failure | Preserve outer changes completed before the inner call |
| A consumed `take` parameter | No guarantee of reversed ownership transfer |
| Files, networking, payments or shared handles | External consistency requires resource transactions |
| Crash, termination or panic | No rollback guarantee |

Possible techniques include delayed writes, field backups, sparse undo logs, chunked storage and failure-path liveness analysis. Restoring an observable, completely overwritten input needs enough information to recover it even when ownership is unique.

Test empty input, first and last failures, two mutable arguments, loop back edges, nested recovery, shared snapshots, sparse writes and full overwrites. Report worst-case additional storage on large inputs. Diagnose unproven explicit promises of zero allocation or no buffer copying. Precise contract syntax and proof rules remain open.
