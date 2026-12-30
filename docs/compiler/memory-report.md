# Collection storage measurements

## Generic collections

The [storage tests](../../tests/storage.rs) measure these instrumented Wasm operations with automatic last-use transfers both enabled and disabled. The checks require balanced references and zero live bytes on return.

| Workload | Copied payload |
| --- | ---: |
| Eight writes through a fallible method and helper to 16,384 unique integers | 0 bytes |
| The same writes with a saved copy | 131,072 bytes |
| Two shared arrays reserved for 16,384 elements with one initialized pair and one initialized integer | 24 bytes |
| Insert 128 integer pairs, then replace one value while a snapshot remains live | 2,944 bytes |
| Append 4,096 two-handle records, take a snapshot, append the array to itself and reverse the result | 65,536 bytes |
| Append 512 integers to two observed integers with room for 32 | 16 bytes |

The map copies 1,920 bytes to grow the two dense arrays. The shared update copies 1,024 bytes of values. Rebuilding the hash index reads the keys and initializes fresh slots. Run `cargo test --locked --test storage` to check these bounds and the failure paths.

In the [batch example](../../tests/fixtures/bulk_arrays.pnd), the snapshot keeps the old rows alive. Only the two handles in each row need copying. The string and nested array payloads remain shared. The [array library](../../sdk/std/array.pnd) uses the known output length for reversal and large batches. A write that needs a private block can leave spare capacity with the original. The counters measure existing payload bytes moved between managed blocks. They exclude writing a new element, host allocations and native code.

## Array snapshots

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
