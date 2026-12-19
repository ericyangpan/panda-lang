# Tooling and agent interface

[0.1](../compiler/wasm-mvp.md) provides `panda check`, `panda build --target wasm` and `panda run`. [0.2](../compiler/contracts.md) adds structured output to the single-file checker. [0.3](../compiler/ownership.md) adds `panda build --target native`, `panda run --profile memory` and ownership diagnostics. Further commands and schema extensions below are proposals. Humans and agents should receive consistent information about types, permissions, failures and performance from the same compiler checks.

## CLI candidates

| Purpose | Commands |
| --- | --- |
| Projects and packages | `panda new`, `panda add`, `panda remove`, `panda publish` |
| Verification | `panda fmt`, `panda lint`, `panda test` |
| Development | `panda doc`, `panda repl`, `panda lsp`, `panda explain` |
| Queries | `panda inspect`, `panda refs`, `panda callers`, `panda impact` |
| Refactoring | `panda rename`, `panda move`, `panda fix --safe` |
| Contract changes | `panda diff --contracts`, `panda diff --effects` |
| Measurement | `panda bench`, `panda coverage` |

Reuse compiler symbols and types. Coverage, actual allocations and elapsed time require measurements.

## Structured diagnostics · 0.2

For `print(7)` on the first line of `sample.panda`, the entry permits Console but the call lacks `do`. Run `panda check --json sample.panda`. This mode writes one JSON object to standard output. Success has exit code 0, `ok: true` and an empty diagnostics array. Invalid input has exit code 1 and the first diagnostic. Usage errors retain exit code 2 and go to standard error.

```json
{
  "version": 1,
  "ok": false,
  "diagnostics": [
    {
      "code": "E0502",
      "severity": "error",
      "kind": "missing_effect_marker",
      "message": "call to 'print' requires do",
      "primary": {
        "file": "sample.panda",
        "startByte": 0,
        "endByte": 5
      },
      "requiredEffects": [
        "Console"
      ],
      "suggestions": [
        {
          "applicability": "review",
          "edits": [
            {
              "file": "sample.panda",
              "startByte": 0,
              "endByte": 0,
              "text": "do "
            }
          ]
        }
      ]
    }
  ]
}
```

Use zero-based UTF-8 byte offsets with an exclusive end. Calls, declarations, original bindings and first writes need independent locations. Tools use identifiers separately from message text. Multi-file edits need a reviewable diff and a source revision check before application.

Each suggestion is one edit set against the original source. Review the entire set together. Apply insertions from the highest byte offset to the lowest, then check the edited file again. For a missing marker on the receiver in `read().n`, two insertions yield `(do read()).n`. A marker alone does not grant the enclosing function a new capability.

Related diagnostics use `related[].location` and `related[].message`. Specific checks can add expected and actual types or required effects. The fields below describe the longer-term interface.

| Diagnostic | Relevant context |
| --- | --- |
| Type mismatch | Actual and expected types, origin of the constraint, conflicting branches |
| Missing write permission | Binding, parameter and mutating call |
| Effect excess | Direct call, expanded capability difference and propagation chain |
| Unhandled failure | Error set, uncovered cases, propagation or recovery options |
| Write before failure | Loan, first write and later fallible path |
| Possible copy | Storage, use of the old value, cost and proof status |

## Review boundary

Only proven behavior-preserving edits qualify for automatic fixes. Adding `mut`, `uses` or `fails`, widening aliases, ignoring errors and changing recovery policy require review of suggestions and their impact. Keeping or removing an external call with a missing marker represents a design choice.

Compare public success types, failure sets, mutable parameters and effects. Display changes to expanded sets even on unchanged call sites. For example, adding `Network` to `Storage` affects every declaration that uses it directly or indirectly.

## Performance evidence

A static query such as `panda inspect normalize --memory` could show storage reuse, potential copy-on-write, recovery storage and unmet proof obligations. Dynamic profiles separately report peak memory, allocations, copied bytes and call sites. Mark unknowns explicitly. One copy-free run cannot establish a guarantee across all paths.
