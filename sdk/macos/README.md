# macOS driver for Panda GUI

The [AppKit and WebKit driver](window.m) implements the [Panda GUI](../gui/README.md) window operations. Panda supplies the application entry and event loop. The native driver creates an NSWindow and a WKWebView on the main thread, translates system events and applies the decisions returned by Panda. The system WebView manages its network connections, cookies, site storage, subresources and embedded frames. The navigation policy covers top-level requests and responses.

## Build

The [native compiler](../../docs/compiler/llvm.md) in a macOS kit contains LLVM, the Mach-O linker and the precompiled GUI driver. The application entry and navigation logic compile with `panda` alone. An installed kit requires no Xcode, Command Line Tools or Swift compiler to produce the executable.

The optional bundle helper uses Python 3.9 or newer, `sips`, `iconutil` and `codesign` for resources and local signing. The application contains no Swift host or Swift runtime dependency.

From the repository root, build the [DeepSeek application](../../examples/desktop/deepseek/README.md) using `panda` on `PATH`. To select a local compiler, add `--panda target/release/panda`.

```sh
python3 sdk/macos/build.py examples/desktop/deepseek --name DeepSeek \
  --id dev.dotpanda.examples.deepseek
```

The [packager](build.py) invokes `panda verify` and `panda build --target native --host gui --locked`. It wraps the native executable in an application bundle and includes the localized resources. An optional project-level `AppIcon.png` must be square and at least 16 × 16 pixels. The packager includes standard ICNS sizes up to the source resolution, with a maximum of 1024 × 1024 pixels. Builds target macOS 13 or later on the build machine's architecture. A local ad hoc signature covers the bundle. Public distribution requires separate signing and notarization.

Both `build.py` and `test.py` pass `--optimize size`, `--optimize balanced` or `--optimize speed` to the compiler. Omit the option for the compiler's [balanced default](../../docs/tooling/cli.md#native-optimization). Use a different `--out` directory per mode to keep multiple builds.

Use a unique reverse-DNS bundle identifier. The default output directory is `PROJECT/target/macos` and the default name is the project directory name. Set `--out` and `--name` to override them. A matching existing Panda GUI bundle can be replaced. Other applications are preserved.

## Checks

```sh
python3 sdk/macos/test.py
python3 sdk/macos/test.py --optimize size
python3 sdk/macos/test.py --optimize speed
```

The offline checks cover the Panda GUI tests, relocation, signatures, icon sizes, linked libraries and the single application executable. The default check also compares the executable's machine code with an explicit `--optimize balanced` build.

Add `--projection` to compile and run the [Objective-C driver test](tests/projection.m) for URL projection and completion of navigation decisions. This separate SDK test requires Clang.

Add `--live` to load the public example site in a hidden, nonpersistent WebView. This mode checks the approved origin, WebKit completion and the presence of an enabled control without interacting with the page. The normal application uses its persistent WebKit data store.
