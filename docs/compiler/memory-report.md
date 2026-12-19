# Panda 0.3 · Collection storage measurements

Each program starts with 16384 signed 64-bit elements set to 1. It updates eight positions and computes nine position-weighted sums. A snapshot preserves the state before a write. Each program computes the same sums, either immediately or from a retained snapshot.

| Input | Last use | Allocations | Pool hits | Retains | Releases | In-place writes | Copied bytes | Peak live bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Exclusive buffer | On | 1 | 0 | 0 | 1 | 8 | 0 | 131072 |
| Exclusive buffer | Off | 1 | 0 | 0 | 1 | 8 | 0 | 131072 |
| Unique array | On | 1 | 0 | 0 | 1 | 8 | 0 | 131072 |
| Unique array | Off | 2 | 0 | 1 | 3 | 7 | 131072 | 262144 |
| One snapshot | On | 2 | 0 | 1 | 3 | 7 | 131072 | 262144 |
| One snapshot | Off | 2 | 0 | 2 | 4 | 7 | 131072 | 262144 |
| Eight snapshots | On | 9 | 0 | 8 | 17 | 0 | 1048576 | 1179648 |
| Eight snapshots | Off | 9 | 0 | 9 | 18 | 0 | 1048576 | 1179648 |

Each row measures the instrumented Wasm program. Allocations count new dynamic blocks. Pool hits reuse released blocks of the same size. Live and copied bytes count element payloads. Headers, free blocks, literal templates, Wasm page slack, compiler and host memory are excluded. In-place writes count updates to a unique block. Every run finishes with zero live blocks and bytes.

The buffer explicitly transfers ownership. The unique array has an ordinary assignment whose original binding is never read again. Disabling automatic last-use transfer preserves that extra reference until function exit. Retaining one or eight snapshots keeps the corresponding old values observable, so each first write after sharing needs an independent block.

The expected sums are 134225920, 134226244, 134519913, 135407849, 135962174, 137401314, 138174799, 140123647, 141074796. The [workload generator](../../tools/memory-workloads.mjs) compares every line with a BigInt reference for both Wasm profiles, the ordinary module in Node.js and a native executable. The table measures storage operations only. It makes no throughput or native allocation claim.

## Reproduce

Run these commands from the repository root with Rust and Node.js on PATH.

```sh
cargo build --locked --release
node tools/memory-workloads.mjs target/release/panda 16384
```
