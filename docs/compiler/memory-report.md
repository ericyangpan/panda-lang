# Collection storage measurements

## Generic collections

The [storage tests](../../tests/storage.rs) measure these instrumented Wasm operations with automatic last-use transfers both enabled and disabled. The checks require balanced references and zero live bytes on return.

| Workload | Copied payload |
| --- | ---: |
| Eight writes through a fallible method and helper to 16,384 unique integers | 0 bytes |
| The same writes with a saved copy | 131,072 bytes |
| Two shared arrays reserved for 16,384 elements with one initialized pair and one initialized integer | 24 bytes |
| Insert 128 integer pairs, then replace one value while a snapshot remains live | 2,944 bytes |
| Insert 512 integer pairs, then reject one replacement, with the check before or after the update | 8,064 bytes |
| Append 4,096 two-handle records, take a snapshot, append the array to itself and reverse the result | 65,536 bytes |
| Append 512 integers to two observed integers with room for 32 | 16 bytes |
| Truncate 16,384 integers to three while a snapshot remains live | 24 bytes |
| Clear 16,384 integers while a snapshot remains live | 0 bytes |

The 128-entry map copies 1,920 bytes to grow the two dense arrays. The shared update copies 1,024 bytes of values. The 512-entry map copies 8,064 bytes for growth and zero bytes for the rejected replacement. This holds for both a direct setter and a checked helper. Rebuilding the hash index reads the keys and initializes fresh slots. Run `cargo test --locked --test storage` to check these bounds and the failure paths.

In the [batch example](../../tests/fixtures/bulk_arrays.panda), the snapshot keeps the old rows alive. Only the two handles in each row need copying. The string and nested array payloads remain shared. The [array library](../../sdk/std/array.panda) uses the known output length for reversal and large batches. A write that needs a private block can leave spare capacity with the original. The counters measure existing payload bytes moved between managed blocks. They exclude writing a new element, host allocations and native code.

The [map lookup test](../../tests/storage.rs) inserts one integer pair, then reads and replaces it 4,096 times. It requires zero retains and zero copied bytes with last-use transfers enabled and disabled. [Read-only inputs](ownership.md#storage-and-measurement) preserve the caller's storage through nested lookups. A separate test returns a child array through a read-only parameter. Its first write copies exactly 256 bytes if another live page still owns the 32-element row, and zero when the page was a temporary.

The [nested comparator test](../../tests/storage.rs) checks source attribution. `collections.sorted` and `collections.unique` charge their internal storage work to the public call. If a comparator allocates or calls another library function, each of its operations keeps its own location. Summing those locations counts every event once, including calls inside another sort.

`for word in text.words()` holds a snapshot of the input and copies each word as the loop reaches it. The `words` site counts those materializations. Breaking the loop skips the remaining words. `text.words().length()` scans once without allocating an array or individual words. Storing `text.words()` in a variable materializes an `Array[String]`. All three expressions retain the same pre-optimization `HeapAlloc` restriction.

The [word loop test](../../tests/storage.rs) uses a literal containing 4,096 single-byte words. Direct counting allocates zero blocks. Iterating all the words without keeping them uses one block and 4,095 pool hits. Collecting the array uses 4,097 blocks, including the array itself. Both backends use the same Unicode `White_Space` bit masks. Only programs with grapheme views include the full grapheme boundary table.

## Heap footprint and reuse

`heapBytes` counts the dynamic heap reserved since entry, including 16-byte headers and the rounded capacity of all active and free blocks. It never decreases during an invocation. A pool hit adds zero. The per-site values show which operations extended the heap. `peakLiveBytes` counts the largest simultaneous live capacity, excluding headers. Neither measure includes Wasm page slack, static data, the 1 KiB free-list index, the compiler or host allocations.

The Wasm allocator uses exact word counts through 512 bytes and above 1 MiB. Between those boundaries, up to and including 1 MiB, it uses eight size classes per doubling. The maximum extra payload is less than one eighth of a request. The free lists are indexed by physical size. A matching bucket alone cannot establish that a block fits. The initialized length stays independent of this capacity, including for rows that occupy several words.

The [variable-capacity program](../../tests/fixtures/variable_capacity.panda) reserves 1 through 4,096 integer slots in turn. Its 4,096 requests create 112 blocks and reuse 3,984. The report shows 32,768 peak live bytes and 421,632 heap bytes. The same program must finish under the [worker limits](../language/concurrency.md) with a sum of `8390656`.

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

Each row measures the instrumented Wasm program. Allocations count new dynamic blocks. Pool hits reuse released blocks of the same physical size. Live bytes include rounded payload capacity. Copied bytes count initialized payload moved between blocks. Both exclude headers, free blocks, literal templates, Wasm page slack, compiler and host memory. In-place writes count updates to a unique block. Every run finishes with zero live blocks and bytes.

The buffer explicitly transfers ownership. The unique array has an ordinary assignment whose original binding is never read again. Disabling automatic last-use transfer preserves that extra reference until function exit. Retaining one or eight snapshots keeps the corresponding old values observable, so each first write after sharing needs an independent block.

The expected sums are 134225920, 134226244, 134519913, 135407849, 135962174, 137401314, 138174799, 140123647, 141074796. The [workload generator](../../tools/memory-workloads.mjs) compares every line with a BigInt reference for both Wasm profiles, the ordinary module in Node.js and a native executable. The table measures storage operations only. It makes no throughput or native allocation claim.

## Reproduce

Run these commands from the repository root with Rust and Node.js on PATH.

```sh
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
node tools/memory-workloads.mjs target/release/panda 16384
```
