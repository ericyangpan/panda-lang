# External effects and authority

**Accepted design.** Programs declare requirements. Compilers verify contracts. Environments grant authority.

## Function contracts

**Functions have no external effects by default.** A function without `uses` may still write through an explicit `mut` parameter or a `!` receiver, fail under `fails` or allocate unless a restriction forbids it. Omitting `uses` alone cannot justify reordering, merging or dropping calls. Time, external randomness, files, the console, networking, environment variables and shared mutable state require explicit capabilities. `uses` bounds what the function may call. `do` marks the immediate external operation. Neither one grants runtime access. Combine propagation and effects in the order `try do`.

| Call | Meaning |
| --- | --- |
| `sum(items)` | Pure computation |
| `do clock.now()` | Read an external clock |
| `items.sort!()` | Modify the receiver |
| `try do connection.refresh!()` | Modify the receiver, interact externally and propagate failure |

`do` has no loop or asynchronous meaning. Reject a missing marker, a marker on a call without external requirements and a missing capability as distinct problems. Handling a failure does not undo an external effect.

## Capability identities

| Declaration source | Example | Role |
| --- | --- | --- |
| Trusted platform interface | `Network`, `Clock`, `FileSystem.Read` | Primitive identity for an external resource category |
| Interface with `within` | `Payment` | A named business capability with operations and an implementation ceiling |
| Transparent set | `effects Storage = FileSystem.Read, FileSystem.Write` | A reusable union of existing identities |

Import names using the [module rules](namespaces.md). A primitive such as `Network` is neither a runtime object nor the `http` module. Ordinary source cannot mint trusted primitives. An ordinary interface declaring a method with `uses Network` still requires its caller to cover `Network`. It acquires no independent capability identity.

## Capability boundaries

**`uses` declares requirements. `within` bounds implementations.** Use `within` only at a capability interface or on an associated effect declaration. It is unavailable on ordinary functions, methods and `main`. The initial ceiling consists of primitive capabilities or transparent sets of them. Nested abstract ceilings are deferred.

```panda
interface Payment
  within Network

  fn name() -> String

  fn charge(amount: Money) -> Receipt
    fails PaymentError
    uses Payment

extend Stripe as Payment
  fn name() -> String => "Stripe"

  fn charge(amount: Money) -> Receipt
    fails PaymentError
    uses Network

    try do charge_over_network(amount: amount)

fn checkout(order: Order, payment: Payment) -> Receipt
  fails PaymentError
  uses Payment

  try do payment.charge(amount: order.total)
```

Assume the helper translates transport failures into `PaymentError`. The same `Payment` declaration names an interface type and its capability. A caller selects an instance explicitly, for example `payment: stripe as Payment`. There is no implicit provider search and no `provide` or `provides` construct.

**Declare what you need. Provide how it works.** The caller chooses the implementation explicitly. Two parameters can carry different instances of the same capability. No global registration is required.

**Possession does not imply permission.** Passing a payment value or calling `name()` needs no payment effect. Calling `charge` through that view requires `uses Payment` and `do`. Only operations explicitly marked with the interface's own effect may encapsulate primitive requirements within its ceiling. Every other method obeys ordinary contract compatibility. Check each implementation body against its declared contract, then check its underlying requirements against the ceiling.

| Change | Required result |
| --- | --- |
| `checkout` calls an HTTP helper under `uses Payment` | Reject the uncovered `Network` call. |
| `Stripe.charge` reads a file as well as posting a charge | Reject the undeclared effect or the widened implementation exceeding `within Network`. |
| `Stripe.name` reads the clock | Reject the implementation because `name` declares no external requirements. |
| The host denies a network endpoint | The declaration cannot override that denial. |

## Associated effects

```panda
interface Source
  errors Error
  effects Access within FileSystem.Read, Network

  fn read() -> String
    fails Error
    uses Access

fn load[S: Source](_ source: S) -> String
  fails S.Error
  uses S.Access

  try do source.read()
```

An implementation explicitly binds `Access` to a subset of its ceiling. A generic body may propagate that set. Knowing `S.Access` is a subset of `Network` would not establish that it contains `Network`. Reject an independent network call without sufficient permission. Check generic markers against local contracts, independent of later optimization. Use `effects Access = ()` to bind the empty set. Inside the generic function `do source.read()` is required even when one implementation is pure. A call to `load` on that concrete implementation omits `do`. Two parameters with the same bound keep distinct effect projections. A public contract can use a private transparent group if every expanded capability is public.

## Entry points and reporting

**Requirements may propagate. Authority must be explicit.** **Authority is scoped. Requirements are transitive.** An entry may declare `uses Payment, Console`. Keep `Payment` intact when checking calls. Separately derive the host requirements, such as `Network` through `Stripe.charge` and `Console` directly. With unresolved dispatch use a reliable published upper bound. Unknown requirements cannot establish an empty set.

No second permission list belongs in `Panda.toml`. A dependency can change its underlying requirements without changing a caller's business contract. Preserve provenance and compare both the per-capability paths and the resulting primitive sets. A policy that rejects new requirements needs a trusted comparison baseline. A lockfile alone records dependency identity.

Use `panda inspect main --json` to distinguish the [entry contract](../compiler/first-programs.md), direct call requirements and transitive host requirements. The [tools](../tooling/verification.md#inspecting-effects) retain a separate path for each reachable implementation. A linked interface value can select any of its checked implementations. Generic specializations use their concrete targets. An opaque witness or declaration without an implementation uses the published ceiling. Only a checked result can establish an empty host requirement. Host policy controls precise files and endpoints. A capability category alone cannot guarantee business intent.
