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

## Successive edits

The [ledger sequence](../../benchmarks/agent/ledger) adds credits, debits, atomic transfers and request deduplication to one CLI. Each step retains the earlier input cases. There are 14 distinct cases and 35 executions across four steps for one attempt per step. Without `--attempts`, the scorer checks the same [complete reference](../../benchmarks/agent/ledger/src/main.panda) against each cumulative suite. This self-test makes no agent calls and reports no aggregate first-pass rates.

```sh
panda verify benchmarks/agent/ledger
python3 tools/agent-benchmark.py --sequence ledger --panda target/release/panda
python3 tools/agent-benchmark.py --sequence ledger --prompts --step 1
```

Start one fresh session for the sequence. Reveal only the selected prompt at each step. The agent receives its own previous implementation and earlier requirements. Keep the [cases](../../benchmarks/agent/ledger/steps.json), reference, [acceptance probe](../../benchmarks/agent/ledger/src/main_test.panda) and future prompts outside its workspace. Fix the tool policy, feedback, compiler, documents and round limit in advance. Save every complete candidate **before** running the compiler or tests, including failed first attempts. Use the last candidate of one step as the starting point for the next. Record any change of session or model alongside the submissions.

```text
submissions/ledger/
  01/01.panda    initial program
  01/02.panda    repair
  02/01.panda    first edit
  02/01.json     optional measured usage for that edit
  03/01.panda    second edit
  04/01.panda    third edit
```

Number attempts from `01.panda` in each step, without gaps. With `--prompts`, `--step N` selects a single prompt. With scoring, it includes steps 1 through N. Omit `--step` to score the complete sequence. A missing final submission or any failed step's final candidate gives exit status 1. A skipped step followed by another submission is invalid.

```sh
python3 tools/agent-benchmark.py --sequence ledger --attempts submissions --step 2 --panda target/release/panda
python3 tools/agent-benchmark.py --sequence ledger --attempts submissions --panda target/release/panda
```

Every attempt needs matching stdout, zero live storage blocks, exactly `Console` in both declared entry effects and host requirements, and only the allowed entry failures. The scorer compares public contracts with the fixed reference using a checked `panda diff`, checks a static path from `main` to `post` via `panda inspect --impact` and adds the independent probe to a temporary copy for `panda test`. The probe calls `post` directly and checks balances after success, insufficient funds and overflow. A partial query, failed probe or failing candidate test cannot earn a pass. A reference path establishes a static relationship. The case suite supplies the behavioral evidence.

### Version 2 report

The independent tasks retain report version 1. The protected Panda sequence uses version 2 and includes hashes of the compiler, scorer, fixtures and snapshots. Each step's `previousSha256` identifies the preceding step's last submitted snapshot. The scorer can verify the saved history of outcomes only. The collector controls what the agent actually saw.

For submissions, `summary.generation` covers the initial program and `summary.edits` covers the subsequent steps. The same fields at the top of `summary` cover all selected steps.

| Metric | Meaning |
| --- | --- |
| `firstPass` | Steps whose first candidate passes all gates. Divide by `steps` and report `attempted` alongside it. |
| `firstCheck`, `firstFunctional`, `firstPermissions` | Steps passing the corresponding gate on the first candidate. |
| `passed` | Steps whose final candidate passes every gate. |
| `repairRounds` | Number of candidates submitted after each step's first attempt, including unsuccessful repairs. |
| `editRegressions` | Previously passing cases lost between one step's last candidate and the next step's first candidate. A compile failure loses every previously passing case. |
| `regressedCases` | Edit regressions plus any further losses between attempts within each step. |
| `permissionViolations`, `contractViolations` | Attempts violating the effect policy or contract checks, respectively. A single attempt can violate both. |
| `usage` | Recorded totals across submitted attempts. Each field remains null if any included attempt lacks that measurement or there are no attempts. |

The case array starts with `inheritedCases` historical results and ends with `newCases` results for the current requirement. `attempts[].violations` identifies contract failures independently of stdout. Entry and host effects appear separately.

Usage sidecars are optional JSON objects. Record only observed, nonnegative integer counts. `inputTokens` includes cache hits, `cachedInputTokens` requires and cannot exceed `inputTokens`, and `outputTokens` counts generated tokens. The scorer sums input and output once for `tokens`, or accepts a standalone total. `costUsdMicros` records the actual charge in millionths of a US dollar and `durationMs` records measured elapsed milliseconds for that attempt. Source length and scorer runtime supply no billing information. Keep the counting and pricing conventions fixed across comparable runs.

### Cross-language I/O comparison (version 3)

Set `--language` for **all** runs in a comparison, including Panda. Give each fresh session the target language and the same [business prompts](../../benchmarks/agent/ledger/io-prompts.json), one at a time. Keep a separate submission root per language so usage sidecars stay with their source. Use `ledger/01/01.panda`, `ledger/01/01.py` or `ledger/01/01.ts` under that root.

```sh
python3 tools/agent-benchmark.py --sequence ledger --language panda --prompts --step 1
for language in panda python typescript
do
  python3 tools/agent-benchmark.py --sequence ledger --language "$language" --attempts "submissions/$language"
done
```

Each case gets a fresh working directory and process. A pass requires exit status zero and byte-exact stdout. The same 14 inputs and expected outputs run cumulatively on all three runtimes. Python runs with the scorer's interpreter in isolated mode. TypeScript uses local Node with built-in type stripping (tested on Node 24), without type checking or package installation. Panda uses `panda run --locked`. Evaluate only trusted source. The fresh directory provides no security isolation.

Compare `generation.firstPass`, `edits.firstPass`, `repairRounds`, regressions and measured usage in `summary`. Runtime versions and hashes identify the environment. The protected Panda prompts and checks remain a separate experiment. Omitting `--attempts` checks the selected reference only. Exact copies of that reference are rejected as submissions. Keep reference code away from the agent and review source for copying before reporting results.

### Twenty-step I/O sequence

`ledger-long` continues the same four business prompts through 16 more edits. The later changes combine CSV reporting, atomic groups, reversals and account policies. Continue from the agent's own fourth program. Include the first four recorded steps unchanged under `submissions/<language>/ledger-long/`. When comparing trials, count that shared prefix only once.

```sh
python3 tools/agent-benchmark.py --sequence ledger-long --language python --prompts --step 5
python3 tools/agent-benchmark.py --sequence ledger-long --language python --attempts submissions/python
```

Select `panda`, `python` or `typescript` explicitly. Give the agent only the current prompt. Keep the scorer, future prompts, inputs and expected-output model in a separate workspace. The same version 3 report covers one generation and 19 edits. With one candidate per step the cumulative suite runs 451 cases across 34 distinct inputs. A separate Python model computes the expected bytes for the additional inputs. This sequence requires recorded attempts for scoring and provides no reference run.
