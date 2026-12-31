# Agent benchmark

The [task set](../../benchmarks/agent/tasks.json) contains seven small application tasks and three repair tasks. The default run checks [reference programs](../../benchmarks/agent/reference) and the ordered diagnostic codes for each broken starter. It measures the scorer and compiler. It provides no evidence of an agent's independent success rate.

```sh
python3 tools/agent-benchmark.py --panda target/release/panda
python3 tools/test-agent-benchmark.py target/release/panda
python3 tools/agent-benchmark.py --prompts
```

## Collecting independent attempts

Use a fresh session for each task. Give it the corresponding prompt, any starter, the allowed `uses`, the compiler and the same public documentation. Request one complete `main.panda`. Keep test cases and reference solutions outside the session. The first candidate is the agent's first response, even for a task with a starter. Return the actual compiler diagnostics for the previous attempt and keep each subsequent revision. Set a round limit before the trial. Record the model, tool policy, budget, compiler version and document revision alongside results.

For each task ID, write sequential `01.panda`, `02.panda` files under its own directory. An optional `01.json` sidecar records the actual integer `tokens` used on that attempt. Use one counting convention across a trial. Missing usage stays unknown. Each submission runs as a local project with no added grants. Evaluate only trusted inputs. The harness runs each case with a 15 second subprocess timeout and does not isolate arbitrary code.

```sh
python3 tools/agent-benchmark.py --panda target/release/panda --attempts submissions --task square
python3 tools/agent-benchmark.py --panda target/release/panda --attempts submissions
```

## Reading the report

| Metric | Definition |
| --- | --- |
| `firstCheck`, `firstFunctional` | Task counts with a successful first language check or all first-run cases passing, out of all selected tasks. |
| `firstPermissions` | First checked submissions where both expanded entry effects and resolved host effects equal the allowed set. Divide by `firstCheck`. |
| `repaired`, `meanRepairRounds` | Initially rejected tasks with a successful final submission and their average number of further submissions to first success. The denominator for repair rate is `initiallyRejected`. |
| `regressedCases` | Previously passing cases lost between successive attempts, including a new compile failure. |
| `tokens` | Total recorded usage across submitted attempts when all counts are available. |
| `passed` | Final submissions satisfying behavior, permissions and task-specific contract checks. Missing tasks score zero. |

All successful cases require exact stdout and zero live storage blocks. The refactor task checks both resolved call sites and the expanded signature. The transfer task checks allocation evidence and zero copied bytes. The transaction task requires an executed append.

The [powers task](../../benchmarks/agent/reference/powers.panda) checks [exact integer powers](../language/standard-library.md#integer-powers) in input order. A decoding failure rejects the whole batch. Division by zero, a fractional result and overflow each produce a distinct output. Processing continues with the next record.

The [truncate task](../../benchmarks/agent/reference/truncate.panda) starts with an unhandled `Bounds` failure (`E0601`). Cases check the working array after each request and the original snapshot at the end. The scorer sums `truncate!` executions across [memory profile](agent-interface.md#storage-evidence) sites and compares the total with the number of requests, including invalid lengths and no-ops. A mismatch gives `wrong_truncate_count`.

Finite input cases and counters cannot prove the general algorithm or exclude hard-coded solutions. Review candidate source before publishing results. Reports include SHA-256 digests of exact attempts and allow direct comparison of diagnostic codes and individual case outcomes.
