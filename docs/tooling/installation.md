# Offline development kits

[`tools/distribute.py`](../../tools/distribute.py) uses Python 3.9 or newer and the standard library. Use a matching kit for macOS, Linux or Windows and the host CPU (x86-64 or arm64). A kit contains one host compiler with precompiled SDK components, SDK sources and bindings, schemas, documentation, examples, the Node Wasm host and selected tools. The embedded runner, WebAssembly compiler and [LLVM IR emitter](../compiler/llvm.md) work without external compiler tools or Node.

## Native build requirements

`panda build --target native` uses LLVM and a platform linker. For a macOS development kit both are part of `bin/panda`. Application builds require no Rust, Cargo, Clang or C compiler. Some runtime functions are implemented in Rust or C and linked from the precompiled SDK.

| Host | Requirements for native applications |
| --- | --- |
| macOS on Apple silicon or Intel | The matching macOS kit. LLVM, the Mach-O linker and system import descriptions are built in. Executables target macOS 13 or later. |
| Linux on x86-64 or arm64 | LLVM `opt` and `llc`, system `ld`, glibc startup files and libraries, and `libgcc_s.so.1`. |
| Windows with MSVC | LLVM `opt`, `llc` and `lld-link`, the MSVC libraries and Windows SDK. |

The external drivers use LLVM 15 or newer with opaque pointers. Running a built executable requires its system libraries and any [granted adapters](../compiler/foreign-bindings.md). It needs no Panda or LLVM installation.

A macOS kit can run directly after extraction. Verify the ZIP against a trusted checksum and run these commands from the extracted directory.

```sh
./bin/panda build examples/0.1/countdown.panda --target native -o countdown
./countdown
./bin/panda build examples/desktop/deepseek --locked --target native --host gui -o DeepSeek
```

The first program prints 3, 2 and 1. The second build produces a native GUI executable. The [macOS packaging helper](../../sdk/macos/README.md#build) can add a bundle, resources and a signature.

## Install

Obtain the installer and the expected archive SHA-256 through a trusted channel. Each command reads a local archive. There is no package download, signing service, background update or global PATH edit. A hash supplied by an untrusted archive distributor cannot establish the publisher's identity.

Use a **new, dedicated** prefix. Set `KIT` to the path to a kit and `SHA256` to its 64 lowercase hex digits. An installation uses a stable executable path across upgrades.

```sh
python3 tools/distribute.py install "$KIT" --sha256 "$SHA256" --prefix "$HOME/.panda-kit"
export PATH="$HOME/.panda-kit/bin:$PATH"
panda --version
panda init hello
panda verify hello
```

On Windows, set `$env:KIT` and `$env:SHA256` and use PowerShell.

```powershell
py -3 tools/distribute.py install $env:KIT --sha256 $env:SHA256 --prefix "$HOME\.panda-kit"
$env:Path = "$HOME\.panda-kit\bin;$env:Path"
panda --version
panda init hello
panda verify hello
```

`status` checks the installation and prints JSON containing `active`, `versions`, `executable` and the active `resources` directory. Copy examples elsewhere before editing them. Modifying managed files blocks switching versions.

The active resources directory contains the [MIT license](../../LICENSE) at `docs/LICENSE`. The installer also accepts older kits that omit this file.

From the active resources directory, `panda verify examples/0.17/tail` checks an application and its sibling library. Keep the relative layout of `examples` and `sdk` when copying the projects. The bundled checks for numbers, UTC conversions, streaming input, worker services, multi-package builds, zlib and SQLite each list their arguments with `--help`. Native and Node tests require their respective toolchains. Compiler source, Rust tests and the release comparison harness require a source checkout. The offline guides keep links to bundled resources and show repository paths for source-only references.

## Upgrade and rollback

Point `KIT` and `SHA256` at a newer verified archive.

```sh
python3 tools/distribute.py upgrade "$KIT" --sha256 "$SHA256" --prefix "$HOME/.panda-kit"
python3 tools/distribute.py status --prefix "$HOME/.panda-kit"
python3 tools/distribute.py rollback --prefix "$HOME/.panda-kit"
```

The installer validates the archive digest, platform, version, inventory, portable filenames and file digests. It stages a full version before replacing `bin/panda` or `bin/panda.exe` in a single filesystem operation. A failed activation can leave an inactive kit under `versions/`. An executable in use on Windows may need to exit before replacement. Close it and repeat the upgrade.

Rollback chooses the largest installed version below the active version. `--version X.Y.Z` selects a particular older kit. Upgrades reject same-version replacement and downgrades. To reactivate a newer version, repeat its verified upgrade. The installer retains inactive versions. Its checks assume a trusted local prefix and do not authenticate changes made by a party able to rewrite all local receipts and files.

## Build paths

Building the compiler and its embedded SDK from source requires Rust 1.88 or newer, Cargo, Clang, the host SDK and linker. Install compatible zlib headers on macOS or Linux to include the [native zlib adapter](../compiler/module-interfaces.md#native-zlib).

The macOS distribution build also needs CMake, Ninja or Make, a C++17 compiler and [LLVM 21.1.8](https://github.com/llvm/llvm-project/releases/tag/llvmorg-21.1.8). Run `python3 tools/build-llvm.py` once per CPU architecture. The [preparation tool](../../tools/build-llvm.py) downloads the pinned source archive, verifies SHA-256 and builds the host libraries in `target/llvm/21.1.8`. For an offline build, supply `--archive /path/to/llvm-project-21.1.8.src.tar.xz`. An alternate `--out` directory requires an absolute `PANDA_LLVM_DIR` pointing to that build directory. The [LLVM notices](../licenses/llvm.txt) accompany the development kit.

`python3 tools/distribute.py build` builds a locked release compiler and checks its bytes for local paths. Use `--install <prefix>` to install a seed or `--target-dir <directory>` to isolate Cargo output. A direct `cargo build` skips the distribution builder's path mapping and uses external LLVM tools. On macOS this development configuration needs Apple's developer tools and optionally a compatible `llvm-as`. Use `cargo build --features embedded-llvm` to test the integrated driver with a prepared LLVM tree. Linux and Windows distribution builds opt in with `PANDA_LLVM_DIR` and still require platform runtime libraries. Rebuild through the distribution tool before sharing a compiler.

The builder applies [rustc path mappings](https://doc.rust-lang.org/rustc/remap-source-paths.html) to the checkout, target, temporary directory, user home, Cargo dependencies and toolchain. [Symbol stripping](https://doc.rust-lang.org/cargo/reference/profiles.html#strip) removes separate linker records. The precompiled SDK uses a separate Rust sysroot mapping. Logical locations such as `/rustc/` and `/cargo/registry/` can still appear. Source literals and explicit program output retain their original bytes.

`create` checks the supplied compiler and scans each uncompressed kit resource for local build roots before writing the archive. A resource error identifies the relative file in the kit and omits the matched path. The [release corpus](../../tools/check-release.py) scans the compiler, seed and generated sample artifacts for known local prefixes in UTF-8 and UTF-16LE. This is a regression check with a finite set of patterns. External linkers can introduce other metadata. On macOS, moving the Rust toolchain can change the linker UUID and code signature without embedding a local path. For byte comparisons, also match the installed toolchain components, including `rust-src`. Keep build directories, debug companions, remapping tables and logs out of a distributed kit.

## Create a kit

Run from a clean Git checkout on the target host. The compiler version must match `Cargo.toml`. Use `target/release/panda.exe` on Windows.

```sh
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
python3 tools/distribute.py create --panda target/release/panda --out target/kits
python3 tools/test-distribution.py target/release/panda
```

`create` prints the version, host, new ZIP path and SHA-256 as JSON. It includes tracked resources from disk, copies the repository's `LICENSE` verbatim to `docs/LICENSE`, uses fixed ZIP metadata and refuses to overwrite an archive. Two runs with identical input bytes, Python and compression library should produce identical archives. Compiler binaries can differ by host and toolchain.

The [distribution checks](../../tools/test-distribution.py) accept a previous Panda binary as an optional second argument. Without one, the test uses a small host executable as the earlier version. They cover rejected archives, a failed activation, recovery and tamper detection. They verify the installed projects, check the standalone examples and exercise the installed compiler, agent scorer and Wasm host in a temporary directory.
