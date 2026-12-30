# Concurrency at program boundaries

**Share code. Isolate state. Join workers.** Each invocation of `fn main()` owns its Wasm store, linear memory, input, output, JSON error paths and host transfer buffers. A process can compile and validate a program once and execute many independent messages concurrently. No mutable binding, exclusive buffer, captured value or borrowed view crosses the invocation boundary. Ordinary Panda calls remain synchronous. There is no task keyword, shared heap or detached language-level thread in this profile.

The embedded host uses 1 to 32 workers. The default is the available parallelism capped at eight. A worker invocation has 64 MiB of linear memory, 25 million Wasm fuel units, a 32 MiB transfer budget for standard and JSON host operations and a 1 MiB message limit in each direction. Fuel is an instruction budget. It does not measure elapsed time. These limits apply to the worker contexts. Ordinary `panda run` keeps its standard execution behavior.

## Batch processing

```sh
printf '10\n-23\n3037000500\n' | panda batch benchmarks/agent/reference/square.pnd --workers 3
```

The output lines are `100`, `529` and `overflow`. The [program](../../benchmarks/agent/reference/square.pnd) reads one UTF-8 line per invocation and handles arithmetic errors locally.

`panda batch` requires the entry's expanded effects to be exactly `Console`. Standard input contains up to 16 MiB and 65,535 lines. LF and CRLF are stripped. A blank line is an empty message and a final newline adds no extra message. Each invocation reads just its own line with `do read_stdin()`. Its output is private until the whole batch succeeds.

The host schedules groups of up to the worker count and joins them in input order. The first failed line in that order aborts the batch. Already scheduled work is joined before returning. No partial stdout is published. Successful output is concatenated without adding separators, up to 16 MiB overall. The [worker tests](../../tests/workers.rs) compare one and many workers and cover failure order, exhaustion and isolation.
