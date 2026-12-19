# External effects

## Function contracts · Accepted

Functions must declare dependencies on external state. Pure functions may allocate and mutate local values. External effects include time, files, networking, console access, environment variables, nondeterministic randomness and shared mutable state.

```panda
fn expired?(deadline: Time, now: Time) -> Bool
  deadline < now

fn expired_now?(deadline: Time) -> Bool
  uses Clock

  expired?(deadline, do clock.now())
```

Reading the clock is an effect. Passing time as a value makes the first function directly testable. The host provides only Console. [0.2](../compiler/contracts.md) checks aliases and declared capabilities. Clock and file operations in these examples illustrate future host APIs.

`uses` appears at the beginning of a function body and forms part of its signature. It bounds permitted capabilities. `do` applies to the immediate external call. A pure call rejects `do`. Local writes, mutable arguments and receiver mutation alone do not require it.

| Call | Permission |
| --- | --- |
| `sum(items)` | Read ordinary arguments |
| `do clock.now()` | Read the clock |
| `items.sort!()` | Change the receiver |
| `do connection.refresh!()` | Change the receiver and use an external capability |

`do` has no asynchronous or failure-propagation meaning. Pure functions can fail. External calls can be infallible. See [recoverable failures](errors.md).

## Composition · Accepted

```panda
effects Storage = FileSystem.Read, FileSystem.Write
effects Backup = Storage, Clock

fn backup(source: Path, target: Path)
  fails FileError
  uses Backup

  data = try do file.read(source)
  stamped = stamp(data, do clock.now())
  try do file.write(target, stamped)
```

Assume `stamp` is pure. Both file operations declare `FileError` and a successful write returns `Unit`.

- Commas combine effects. Expand aliases recursively and remove duplicates. Order has no semantic significance.
- The caller's declaration must cover all direct and indirect effects.
- Missing `do` and missing `uses` are separate errors. A call changing from pure to effectful needs a new marker even if the caller already has that permission.
- A call already marked `do` can acquire new capabilities without a source edit. Review tools must compare expanded sets.
- Handling an error neither reverses external effects nor removes the permissions needed for a call.

## Constraints and tools · Draft

The script has an implicit entry point and may print. Named functions must declare their effects. The checker rejects cycles in aliases. The [0.4 tools](../tooling/agent-interface.md) compare a declaration with the capabilities required by calls in its body and report unused capabilities. Expanding a declaration, an alias or another caller's permissions requires review.

The host controls runtime permissions such as accessible paths and endpoints. A `Network` declaration alone says nothing about a particular address or whether a transmission is appropriate.

Open topics include capability granularity, user-defined effects, module ceilings, closure capture, effect polymorphism, chained calls, asynchronous execution, foreign functions and unrecoverable errors.
