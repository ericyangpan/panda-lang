# Native compilation with LLVM

`panda build --target native` lowers [verified PIL](pil.md) directly to LLVM IR. The [host driver](../../src/llvm_driver.rs) links machine code for the current platform with SDK components embedded in the Panda compiler. There is one native build path. WebAssembly remains the default target.

## Build and inspect

From the repository root, build an executable and a separate IR file.

```sh
mkdir -p target
panda build examples/0.1/countdown.panda --target native -o target/countdown
./target/countdown
panda build examples/0.1/countdown.panda --target native --emit llvm-ir -o target/countdown.ll
```

The executable prints 3, 2 and 1 on separate lines. `--emit llvm-ir` requires an explicit `-o` and works without any host toolchain. The resulting text contains the program and declarations for the runtime functions it calls. The runtime ABI and data layouts are private. LLVM IR output precedes optimization, so this form rejects an explicit `--optimize` option.

## Toolchain boundaries

| Operation | Requirements |
| --- | --- |
| Build Panda itself and its SDK from source | Rust, Cargo, Clang and the [platform development tools](../tooling/installation.md#build-paths) |
| Check Panda programs or emit Wasm or LLVM IR | The prebuilt Panda compiler |
| Build a native Panda application | The macOS kit alone, or the [host requirements](../tooling/installation.md#native-build-requirements) for Linux and Windows |
| Run the executable | The operating system, any linked system libraries and any explicitly granted services |

The [SDK build](../../build.rs) compiles the [shared host services](../../sdk/bridge/support.rs), [portable runtime](../../sdk/llvm/runtime.c), [collection storage](../../sdk/llvm/rows.c) and available platform components once for the compiler's target. Application builds use these objects directly. They do not invoke Rust, Cargo or a C compiler. Applications can contain statically linked code implemented in Rust or C. A separate native adapter supplied by an application developer has its own build requirements.

### Embedded LLVM

The macOS kit links LLVM and [LLD](https://lld.llvm.org/) into the compiler. A [small private bridge](../../src/llvm_driver/embedded/driver.cpp) parses the generated IR, verifies the module and writes a bitcode object. LLD generates machine code and links it in the same process. Each kit includes one CPU target and one linker dialect. Mach-O, ELF and COFF share this interface. The embedded ELF and COFF drivers still use the host runtime libraries and startup files.

The [macOS driver](../../src/llvm_driver/macos.rs) supplies import descriptions for the system libraries used by Panda. At compiler build time a [generator](../../src/llvm_driver/imports.rs) reads symbol names and library install names from linked images of Panda's own SDK objects. Application builds use these descriptions with default library searches disabled. The Apple SDK, Xcode, Command Line Tools and separately installed LLVM tools are unnecessary. The linked executable uses the system libraries on the target Mac. The LLVM code generator and linker stay in the compiler.

### External tools for compiler development

A source build without the `embedded-llvm` feature can use an existing toolchain. The [macOS adapter](../../src/llvm_driver/macos/external.rs) uses a compatible `llvm-as` if present. Otherwise Apple's `swift-frontend` reads LLVM IR with standard imports disabled. The system linker consumes the resulting bitcode. The [Linux and Windows adapter](../../src/llvm_driver/llvm.rs) uses `opt` and `llc` with the platform linker. All configurations stage outputs privately and publish them only after linking succeeds.

## Optimization

The [native optimization mode](../tooling/cli.md#native-optimization) selects LLVM function attributes and a set of precompiled objects. All three modes use the same checked program.

| Mode | Panda functions | Portable runtime | Compact GUI decoder and macOS driver |
| --- | --- | --- | --- |
| `size` | `minsize optsize` | `-Oz` | `-Oz` |
| `balanced` (default) | `optsize` | `-Os` | `-Oz` |
| `speed` | No size attributes | `-O2` | `-O2` |

The portable runtime includes the collection implementation and the C interface to platform components. The precompiled shared host services have a single size-optimized implementation. On Apple silicon, the linker combines the program with the precompiled bitcode for the portable runtime and any selected platform driver. In `size` mode the macOS linker also omits executable symbol exports. On Linux this mode strips the ordinary symbol table. File sizes depend on the host, alignment and tool versions.

## Code generation

The [emitter](../../src/llvm/mod.rs) starts at `main` and visits reachable functions in deterministic order. A record or choice uses a flat sequence of integer and reference lanes. A fallible result ends in an error tag. Integer arithmetic uses checked operations, floating-point arithmetic uses LLVM double operations and exact decimal operations share the checked decimal implementation. An inactive choice field owns no references.

A call transfers value arguments to the callee. Ordinary mutable parameters commit changes on success. Where the ownership checker proves that a failure cannot escape after a write, the callee can update the caller's storage directly. Early exits release temporary owners. Arrays share storage until mutation. Checked slices retain their original offsets and borrow the backing storage for their verified lifetimes.

The ordinary command-line entry validates [host grants](../tooling/cli.md). Shared services include file and network operations, typed JSON codecs, numeric conversions and process adapters. The native zlib adapter uses its own [checked interface](../../sdk/llvm/zlib.c) and links system zlib when required. The compiler's [Rust reference translation](../../src/native.rs) is used for compiler checks and native-only edit comparisons. It is outside the executable build path.

## GUI profile

```sh
panda build examples/desktop/deepseek --locked --target native --host gui -o target/DeepSeek
python3 sdk/macos/build.py examples/desktop/deepseek --name DeepSeek \
  --id dev.dotpanda.examples.deepseek
```

`--host gui` is an explicit authority choice for a project. The compiler validates the [window plan](../../sdk/window_driver/Panda.pandao) against the entry's reachable capabilities before emitting the three approved calls through a [fixed C ABI](../../sdk/llvm/window.c). The [macOS driver](../../sdk/macos/window.m) creates the window and WebView. Panda owns the event loop and navigation decisions.

The GUI entry does not parse command-line grants. The [DeepSeek example](../../examples/desktop/deepseek/README.md) needs only the portable runtime, the [compact JSON decoder](../../sdk/llvm/json.c) and the GUI components. It links no Rust host library and uses no Swift app entry or process adapter. A GUI requiring additional JSON operations uses the shared codec for the entire program to preserve error paths.

See the [compiler tests](../../tests/llvm.rs), [release corpus](../../tools/check-release.py) and [macOS checks](../../sdk/macos/README.md#checks) for application and SDK validation.
