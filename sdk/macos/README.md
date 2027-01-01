# Experimental macOS WebView SDK

A [Panda package](webview/src/webview.panda) and a reusable [native window host](host/Browser.swift) support one macOS window at one HTTPS origin. An application defines the site, window geometry and external link policy in Panda. No Swift source, HTML or credentials are needed in the application project. The [DeepSeek example](../../examples/macos/deepseek/README.md) is a complete consumer.

## Build a local app

Use a Mac with Python 3.9 or newer, a Swift 6 toolchain, the macOS SDK, Rust and a Panda compiler on PATH. The build targets macOS 13 or later on the build machine's architecture. From the root of this checkout, run the following commands.

```sh
panda verify sdk/macos/webview
python3 sdk/macos/build.py examples/macos/deepseek --id dev.dotpanda.examples.deepseek
open examples/macos/deepseek/target/macos/DeepSeek.app
```

Pass `--panda path/to/panda` to use a specific compiler. Pass `--out directory` for a different build location. Use a distinct bundle identifier per application. The packager verifies the project, runs `panda build --target native --locked`, reads the compiled program's launch reply, builds the AppKit host and icon, then signs the helper and the app with a local ad hoc signature. Only build trusted projects. The output is for local use. Distribution requires separate signing and notarization.

## Application contract

Depend on the `webview` source package by [relative path](../../examples/macos/deepseek/Panda.toml) and refresh the lock with `panda pkg lock` after changing the dependency. The application entry calls `try do webview.run(window)` with `fails webview.Error` and `uses Console`.

| Window field | Contract |
| --- | --- |
| `title` | The window title and bundle filename. The packager accepts 1 to 63 letters, digits, underscores, spaces, hyphens or periods, starting with a letter, digit or underscore. |
| `host` | One lowercase ASCII domain name. Use the DNS name alone, for example `chat.deepseek.com`. The host loads its HTTPS root. |
| `width`, `height` | Initial content size in points. Defaults to 1140 by 800. The saved frame takes precedence on later launches. |
| `min_width`, `min_height` | Minimum content size in points. Defaults to 600 by 440. Each minimum must fit its initial dimension. |
| `external_links` | Defaults to false. If enabled, a main-frame link activation to another accepted HTTPS domain can open the system browser. |

The compiler checks width values against `Int[320..=8192]` and height values against `Int[240..=8192]`. The library checks domain syntax, nonblank titles and relationships between dimensions. A rejected window fails with `WindowError.InvalidWindow`.

## Runtime boundary

The native app entry is `Contents/MacOS/WebView`. Swift owns AppKit's main thread, the window, system menus, file picker, WebKit delegates and operating system calls. It starts `Contents/Helpers/PandaApp`, a native Panda executable, to handle a launch or navigation event. Each helper invocation reads one UTF-8 JSON request from standard input and returns one JSON reply. The host runs the helper off the UI thread and caches up to 64 distinct navigation decisions for this window. A missing helper or invalid launch reply stops startup. A failed policy check cancels the navigation.

Panda's `Console` contract covers the helper's input and output. The Swift host and WebKit have their own operating system permissions. The compiler cannot infer or restrict their network activity from `uses Console`. This SDK uses no in-process Panda callback, Wasm runtime, or special compiler extension. Plain `panda run` expects a protocol request on stdin. It cannot open a Mac window by itself.

The [navigation policy](webview/src/navigation.panda) accepts the exact configured site over HTTPS on the default port, without URL credentials. A same-site popup opens in the current view. Other top-level navigations require a permitted external link activation or are cancelled. The explicit toolbar command opens the configured home page in the system browser. A response is checked again before display. This controls top-level navigation only. WebKit manages subresources, embedded frames, cookies and site storage. Cross-origin login popups may require a regular browser.

The helper receives the scheme, hostname, port, a credential-presence flag and two navigation flags. Paths, queries, fragments, cookies and page contents stay out of the application protocol. There is no injected script or page-to-native message handler.

## Offline checks

```sh
python3 sdk/macos/test.py --panda target/release/panda
```

The Mac check packages the sample in temporary storage, relocates the bundle, verifies signatures, exercises the signed native helper and tests the Swift URL projection. It does not launch a browser or contact a site. The portable release corpus also compares the application's protocol on the embedded Wasm host, Node.js and native executables.
