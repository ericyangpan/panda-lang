# Concurrency at program boundaries

**Share code. Isolate state. Join workers.** Each invocation of `fn main()` owns its Wasm store, linear memory, input, output, JSON error paths and host transfer buffers. A process can compile and validate a program once and execute many independent messages concurrently. No mutable binding, exclusive buffer, captured value or borrowed view crosses the invocation boundary. Ordinary Panda calls remain synchronous. There is no task keyword, shared heap or detached language-level thread in this profile.

The embedded host uses 1 to 32 workers. The default is the available parallelism capped at eight. A worker invocation has 64 MiB of linear memory, 25 million Wasm fuel units, a 32 MiB transfer budget for standard and JSON host operations and a 1 MiB message limit in each direction. Fuel is an instruction budget. It does not measure elapsed time. These limits apply to the worker contexts. Ordinary `panda run` keeps its standard execution behavior.

Use [`panda verify --host`](../tooling/verification.md#aggregate-verification) to check the expanded entry contract and compile the worker module before deployment. Each host enforces the same contract at startup.

## Batch processing

```sh
printf '10\n-23\n3037000500\n' | panda batch benchmarks/agent/reference/square.panda --workers 3
```

The output lines are `100`, `529` and `overflow`. The [program](../../benchmarks/agent/reference/square.panda) reads one UTF-8 line per invocation and handles arithmetic errors locally.

`panda batch` requires the entry's expanded effects to be exactly `Console`. Standard input contains up to 16 MiB and 65,535 lines. LF and CRLF are stripped. A blank line is an empty message and a final newline adds no extra message. Each invocation reads just its own line with `do read_stdin()`. Its output is private until the whole batch succeeds.

The host schedules groups of up to the worker count and joins them in input order. The first failed line in that order aborts the batch. Already scheduled work is joined before returning. No partial stdout is published. Successful output is concatenated without adding separators, up to 16 MiB overall. The [worker tests](../../tests/workers.rs) compare one and many workers and cover failure order, exhaustion and isolation.

## Request handling

```sh
panda verify examples/0.15/word_service --host serve
panda serve examples/0.15/word_service --locked --listen 127.0.0.1:8080 --workers 4
```

The host listens on the explicitly selected loopback IP and port. Port zero requests a free port. The first stdout line announces the actual address. Each accepted connection handles one HTTP/1.1 request. `--max-requests N` bounds accepted connections and joins outstanding workers before shutdown. The queue holds up to twice the worker count. A full queue returns 503.

In a second shell, query the [service](../../examples/0.15/word_service/src/main.panda) with the [Panda client](../../examples/0.14/fetch/src/main.panda) or submit a document.

```sh
panda run examples/0.14/fetch --locked --allow-http http://127.0.0.1:8080/status -- http://127.0.0.1:8080/status
curl --data '{"text":"Panda 熊猫 Panda"}' http://127.0.0.1:8080/counts
```

The client prints `online`. The counts endpoint returns `{"Panda":2,"熊猫":1}`. For a local check with an automatically selected port run `python3 tools/check-service.py --panda target/release/panda`.

The service entry must declare exactly `uses Http` after alias expansion. This capability belongs to the active request. It grants no outbound `Network`, file, environment or native access. Every `std.http` operation requires `do` and can fail with `http.HttpError`. The one-shot execution hosts return this error outside a service request.

| Operation | Result |
| --- | --- |
| `http.method()` | Method token. The host admits GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS. |
| `http.target()` | Origin-form target, including the query string, up to 8 KiB. |
| `http.body()` | Exact UTF-8 request body. |
| `http.respond(status: 200, body: text, content_type: "text/plain")` | Stage one reply. Accepts `text/plain` or `application/json` and a status between 200 and 599. The application owns JSON encoding. Statuses 204, 205 and 304 require an empty body. A second successful reply is prohibited. |

An uncaught failure, a trap, resource exhaustion or a missing reply produces a generic 500. A staged reply becomes visible only if `main` succeeds. HEAD omits response bytes while preserving the selected representation length. No data or diagnostics from a failed handler enter the next request.

The local HTTP host accepts up to 64 header fields within 16 KiB and requires a single Host header. Request bodies require one decimal Content-Length and a maximum of 1 MiB. The read deadline is five seconds, with a five-second socket write timeout. Transfer encoding, upgrades, expectations, persistent connections and pipelining are outside this profile. The listener provides neither TLS nor authentication. Use it for trusted local clients. The [HTTP acceptance test](../../tools/check-service.py) checks independent concurrent requests, invalid inputs and client interoperability.
