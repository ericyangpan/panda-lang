# Function contract model

**Accepted design.** Write optional clauses in order, `fails`, `uses`, `forbids`. The compiler checks all three. The first resource guarantee is [`forbids HeapAlloc`](memory.md). [`within`](effects.md#capability-boundaries) bounds implementations and associated effects. It is unavailable as a fourth function clause.

## Signature and implementation

Keep three distinct sets of resolved identities in the signature. The empty set is the default for each clause.

| Clause | Declared set | Meaning when omitted |
| --- | --- | --- |
| `fails` | F, the upper bound on escaping failure types | No recoverable failure may escape |
| `uses` | U, the upper bound on required external capabilities | No external capability may be required |
| `forbids` | B, the set of prohibited operations | No resource restriction is promised |

The body contributes three sets of possible behaviors. Let E contain failures that can escape, A the required capabilities and C the resource operations that may occur. All three checks must hold.

```text
E ⊆ F
A ⊆ U
C ∩ B = ∅
```

Equivalently the allowed resource operations are the known categories outside B. A new category remains unrestricted until explicitly forbidden. No rule needs to enumerate a universal set at the source level. For an unverified operation, absence of evidence cannot prove a prohibition. Report an unknown resource bound separately from an identified allocation site.

The signature is the caller's contract. A smaller implementation footprint can justify a lint diagnostic or a private proof. It cannot silently narrow a public signature.

## Composition

Collect possible behaviors by union over sequential operations, branches and loop bodies, using the language's reachability rules. Include argument evaluation, handlers, generated storage operations and cleanup. Use a fixed point for recursive groups of private summaries. Start from direct operations and known external bounds. A missing external summary must stay unknown.

| Form | Escaping failures | Capabilities and resource costs |
| --- | --- | --- |
| Store a fallible result | The stored error stays in `Result` | Include the call immediately |
| `try` | Propagate one layer of errors | Preserve the work already required |
| `fail error` | Add the error's type | Include evaluation of the error |
| Exhaustive `match` | Include only failures escaping from evaluation and the selected arms | Account for the call and all possible arms |
| `do` | No change | Mark the immediate external call. Its required permissions still need coverage |

Combining **items in one clause** takes their union, including `forbids`. Combining **guarantees inferred from several operations** takes their intersection. If one branch can allocate, the whole function cannot promise allocation freedom. Local recovery can remove an escaping failure but cannot undo a read or a heap request.

At an interface a caller relies on each callee's declared failure and capability bounds and verified prohibitions. A private helper may establish a resource guarantee through local analysis. Combine requirements at the current abstraction level. Trace the primitive needs of capability implementations separately, preserving their source paths. An opaque callback or host call needs a trustworthy bound before it can be used in a restricted function. A caller without restrictions is free to call a restricted function.

## Example

```panda
fn first(_ values: View[Int]) -> Int
  fails Bounds
  forbids HeapAlloc

  try values.get(0).require(Bounds)

fn first_or_zero(values: View[Int]) -> Int
  forbids HeapAlloc

  match first(values)
    Ok(n)  -> n
    Err(_) -> 0
```

The fallback handles `Bounds`. Both paths must still satisfy the allocation guarantee. If the fallback instead logs to the console, the enclosing function needs `uses Console` and a verified allocation bound for the logging call. A `do` marker only addresses the call syntax.

## Aliases

Use `alias` for a transparent type name. Use a kind-specific declaration for a transparent set. Resolve each member in the defining module before checking its kind. The examples assume the short names are visible.

```panda
alias Users = Array[User]
errors LoadError = FileError, ParseError
errors ConfigError = LoadError, Invalid[Config]
effects Storage = FileSystem.Read, FileSystem.Write
effects Backup = Storage, Clock
restrictions Realtime = HeapAlloc
```

Commas combine members. Expand nested sets and deduplicate by identity. Preserve nominal boundaries, generic arguments and paths for diagnostics. Reject mixed kinds, unknown members, ambiguous references and cycles. An effect alias containing `Payment` keeps that identity during call checks. Its underlying resources are tracked separately. `restrictions` groups known restrictions. User-defined primitive restrictions are deferred.

Visibility applies independently to a group's name and its expanded members. A public signature may spell a private group when every exposed member is public. For example, `errors Issues = Overflow` can supply `fails Issues` or `Result[Int, Issues]` in that module. Callers see `Overflow` and cannot import `Issues`. A group that contains a private error or `Invalid[PrivateType]` cannot cross that boundary. The same rule applies to package visibility. Renaming a private group preserves the public contract. Changing its members can change that contract.

[The calculator](../../examples/0.7/calculator/src/main.panda) groups the three possible failures of integer division under `Calculation`. Error groups also work in `Result` signatures. `panda inspect` shows the distinct expanded failures and preserves references to the group. Unused cycles and groups containing non-error declarations fail during checking.

The [result type](../compiler/contracts.md) uses `|` between error alternatives inside `Result[...]`. The comma rule above applies to named sets and clauses. See [associated declarations](interfaces.md#associated-declarations) for implementation-dependent sets.

## Compatibility and diagnostics

For ordinary implementations with fixed parameter, result and mutation contracts, a replacement is no more demanding in these three dimensions when `F_new ⊆ F_old`, `U_new ⊆ U_old` and `B_new ⊇ B_old`. This ordering compares behavioral bounds. Source compatibility still needs a separate check. Removing the last effect can invalidate `do`, and removing the last failure can invalidate `try`, result storage or a match.

Compare expanded public contracts, including changes through private aliases. Preserve an explanation path from the affected caller through the alias or call chain to the specific requirement, violating operation or missing proof. A safe fix must never widen an error set, grant an external permission or drop a resource guarantee.
