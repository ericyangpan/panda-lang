# Panda SDK

The SDK contains standard-library sources, separately versioned packages, runtime code and host adapters. Each has a different entry point for application authors.

| Component | How an application uses it |
| --- | --- |
| [Standard library](../docs/language/programs.md#standard-library) | Prelude names are available directly. Import public modules such as `std.text` and `std.json` with `use`. The compiler includes [Panda implementations](std/text.panda), built-in contracts and runtime operations. |
| [Bundled packages](../docs/compiler/projects.md#bundled-sdk-packages) | Use `panda pkg add <name> --sdk` to add [base64](base64/README.md), [csv](csv/README.md), [hex](hex/README.md) or [url](url/README.md) to a project offline. |
| [GUI](gui/README.md) | Declare `gui` in `Panda.toml` and write `use gui`. The package supplies the common window, WebView, navigation and event contracts. |
| [Window binding](window_driver/Panda.pandao) and [macOS driver](macos/README.md) | Select `--host gui` for a checked native GUI project. The platform provides the window and WebView. |
| [LLVM runtime](../docs/compiler/llvm.md) | `--target native` links precompiled SDK components for the host. |
| [Foreign bindings](../docs/compiler/foreign-bindings.md) | Declare a binding package and grant the corresponding host operation. The resolver generates internal `std.ffi` operations. Source files cannot import `std.ffi` directly. |

The [DeepSeek manifest](../examples/desktop/deepseek/Panda.toml) declares only the GUI package. The [event module](gui/src/events.panda) imports `std.text`, `std.json` and `window_driver`. Imports are local to a source file.
