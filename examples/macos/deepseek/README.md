# DeepSeek Chat for macOS

This independent sample opens the official [DeepSeek Chat](https://chat.deepseek.com/) site in a native Mac window. The [application entry](src/main.panda) uses the experimental [WebView SDK](../../../sdk/macos/README.md). DeepSeek provides the site and authentication. No API key is required.

## Run from a checkout

Use a Mac with Swift 6, the macOS SDK, Python 3.9 or newer and Rust. Run from the repository root with the release compiler at `target/release/panda`.

```sh
python3 sdk/macos/build.py examples/macos/deepseek \
  --panda target/release/panda --id dev.dotpanda.examples.deepseek
open examples/macos/deepseek/target/macos/DeepSeek.app
```

The locally signed app includes both native executables. It can be copied as a whole without the checkout, Python, Rust, Panda or Xcode. It needs internet access to load the site. The app uses the default WebKit data store for its bundle. A first visit can show DeepSeek's sign-in page. Third-party login flows that leave the site may not complete in the window.

Use **⌘R** to reload, **⇧⌘H** to return home, **⌘[** and **⌘]** for history, and **⌘0** for actual size. The compass opens the home page in the default browser. Only the configured chat origin is displayed as a top-level page. User-activated external HTTPS links open separately.

## Test without opening a window

```sh
target/release/panda verify sdk/macos/webview
target/release/panda verify examples/macos/deepseek
python3 sdk/macos/test.py --panda target/release/panda
```

The two Panda checks are portable. The packaging and native integration tests require a Mac.
