# Value bindings for C libraries

`panda pkg bind` checks a declarative [binding plan](../../tests/fixtures/meter.pandao) and writes a new directory containing `Panda.pandai`, `Panda.pandao` and `adapter.c`. The first two files form a dependency. A consumer can check and build that dependency without C source, headers or native libraries. Use a trusted C toolchain to link the adapter separately. An implementation exported from Rust or another language must expose exactly the same C ABI.

```sh
mkdir -p target
panda pkg bind tests/fixtures/meter.pandao -o target/meter
cc -std=c11 -O2 target/meter/adapter.c tests/fixtures/meter.c -o target/meter-adapter
```

In a neighboring application use `panda pkg add meter --path ../meter`, import `meter`, declare `uses Native` and handle `NativeError`. For example `try do meter.smaller(7, than: 4)` returns `4`. Supply `--allow-native ../meter-adapter` to the host when running the application. Standard library functions, checks, package installation and builds never load an adapter from a dependency. Host grants and package versions are independent.

## Plan and ABI

Use format `1`, a package name, a semantic version, ABI `c-values-1` and an `operations` array. Each operation has a Panda `name`, a C `symbol`, a `mode`, ordered `parameters` with external `label` and `type`, and a `returns` type. Each parameter needs a distinct external name. The optional Boolean `labelRequired` defaults to `false`. Set it to `true` for every parameter after the Panda `*` separator. A later parameter cannot switch it off. A lone `_` is invalid. The C plan has no default expressions. Use a Panda wrapper to supply defaults. The plan supports 1 to 128 distinct operations with up to 16 inputs each. The CLI accepts plans up to 1 MiB. Paths, flags, implementation source, effect overrides and allocation guarantees have no place in a plan.

Each `symbol` names a distinct C function. The adapter owns the entry point `main`. It preserves external spellings such as `pnd_min`, `panda_min` and `panda_bridge_read` in declarations, calls and `panda inspect` output. The generator uses `panda_bridge_` for private names. If a declared symbol starts with that prefix, the generator selects the first unused numbered prefix, starting with `panda_bridge_1_`. This choice leaves the binding plan and public interface unchanged.

| Panda shape | C ABI |
| --- | --- |
| `Int` input | `int64_t` |
| `String` input | `const uint8_t *` followed by `size_t` for its exact UTF-8 byte count. An interior zero is data. The view lasts only for the call. |
| `direct`, `Int` result | Return `int64_t` directly. |
| `status`, `Int` result | Return `int` and append an `int64_t *` output parameter. |
| `status`, `String` result | Return `int` and append `uint8_t *`, `size_t` capacity and `size_t *` written count. Write into the supplied buffer only. |
| `status`, `Unit` result | Return `int` with no extra output. |

A status of zero means success. The implementation must initialize all result values on success, respect capacity and keep no pointers. The adapter owns storage. Compile against the actual library declarations or a reviewed [C shim](../../tests/fixtures/meter.c). A generated prototype alone cannot verify an external binary. Arithmetic, resource release and library-specific error handling inside native code remain the adapter author's responsibility.

## Execution and authority

Each call starts one explicitly selected executable, sends bounded length-prefixed values on standard input and reads a framed response on standard output. Pass a path to an ordinary executable in a trusted directory. The three hosts support one such grant per run. An untrusted package cannot select a command, an extra library or linker flags. The wrapper exposes the `Native` requirement, is fallible and cannot satisfy `forbids HeapAlloc`. `panda inspect main --json` reports the reachable operation, C symbol, ABI and exact plan SHA-256 under `hostRequirements.foreignBindings`. The loader regenerates the wrapper and checks the public interface and host effects. Both ends check the same plan identity. Changing even the plan's whitespace requires a matching adapter and package.

The input and output limits are 16 MiB each. Missing permission, a plan mismatch, nonzero status, a failed process, timeout, excess size, invalid UTF-8 and malformed integer output yield `NativeError`. Private output becomes visible only on success. The child process has a ten-second time limit. Native code runs under the host user's operating-system permissions. The protocol checks compatibility. It cannot authenticate a hostile binary, revoke its filesystem or network access or roll back external effects. Review the executable and any libraries it loads before granting it. Reserve standard output for the protocol.

For a checked application entry with reachable C value bindings, `panda inspect main --locked --json` also reports `hostRequirements.foreignExecution.default`. This object identifies the process adapter, the `--allow-native` grant, the separate address space and the host user's operating-system permissions.

On Unix, a standalone native program started with `--allow-native` ignores `SIGPIPE` for the process. If the adapter exits before reading its input, the write fails and Panda can handle `NativeError`. Programs without this grant keep the inherited signal disposition.

Process isolation keeps native pointers outside Panda memory. Batch work to amortize process startup. For a separately audited, in-process adapter see [native zlib](module-interfaces.md#native-zlib). The [integration suite](../../tests/projects/ffi.rs) exercises both approaches.

### Linked GUI driver

Run `panda inspect main --project examples/desktop/deepseek --locked --json` to see every reachable binding and its call path. The `hostRequirements.foreignExecution.gui.eligible` flag records whether the entry passes the GUI build's authority check, including module-wide zlib linkage. If it fails, `gui.reason` gives the first rejection. A passing check leaves profile selection, platform support and access grants to the build and runtime. The [example's navigation tests](../../examples/desktop/deepseek/src/main_test.panda) pin the WebView host and external link policy.

The experimental [GUI SDK](../../sdk/gui/README.md) uses a dedicated native build profile on macOS. With `--target native --host gui`, the compiler checks the exact window plan and links its built-in platform driver into the Panda executable. The window stays on the main thread across calls. The process adapter's isolation, timeout and `--allow-native` grant apply only to ordinary builds. The linked driver shares memory and operating system permissions with the application. Use trusted code and toolchains.

## SQLite example

The [frequency report](../../examples/0.14/frequencies/src/main.panda) counts nonempty input lines in a temporary in-memory SQLite database. The optional first argument is a positive minimum frequency. Results are ordered by descending count, then by UTF-8 byte order. The [shim](../../sdk/bridge/sqlite.c) binds each label as a parameter and finalizes statements and closes the database on every path. Its limit is 250,000 nonempty rows per call.

On macOS or Linux with C11, the SQLite development headers and `libsqlite3`, run the following from the repository root.

```sh
mkdir -p target
panda pkg bind sdk/sqlite/Panda.pandao -o target/sqlite-binding
cc -std=c11 -O2 target/sqlite-binding/adapter.c sdk/bridge/sqlite.c -lsqlite3 -o target/frequencies-adapter
printf 'Ada\nPanda\nAda\n' | panda run examples/0.14/frequencies --locked --allow-native target/frequencies-adapter -- 2
```

The result is `2 Ada`. The application imports the [checked package](../../sdk/sqlite/Panda.pandai). The [host comparison](../../tools/check-sqlite.py) regenerates its interface, checks byte identity and compares query output with an independent counter on all three hosts.
