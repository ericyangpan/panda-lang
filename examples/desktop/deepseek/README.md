# DeepSeek Chat

This independent desktop example opens [DeepSeek Chat](https://chat.deepseek.com/) using [Panda GUI](../../../sdk/gui/README.md). The [Panda application](src/main.panda) owns the entry point, window settings and site policy. The first native platform driver is available on macOS 13 or later.

## Build and open on macOS

The macOS kit contains the [native compiler and linker](../../../docs/compiler/llvm.md). From the repository or extracted kit root, compile a standalone executable with `panda build examples/desktop/deepseek --locked --target native --host gui -o DeepSeek`. This needs no external compiler tools. The [bundle helper](../../../sdk/macos/README.md#build) additionally needs Python 3.9 or newer, `sips`, `iconutil` and `codesign`.

Run from the repository root with `panda` on `PATH`. To select a local compiler, add `--panda target/release/panda`.

```sh
python3 sdk/macos/build.py examples/desktop/deepseek --name DeepSeek \
  --id dev.dotpanda.examples.deepseek
open examples/desktop/deepseek/target/macos/DeepSeek.app
```

The locally signed application contains a single executable. It can be copied as a bundle and run on a compatible Mac without development tools. The WebView uses the site's normal authentication and requires an internet connection. Login flows that leave the configured host may require a regular browser.

Use **⌘R** to reload, **⇧⌘H** to return home, **⌘[** and **⌘]** for history, and **⌘0** to reset zoom. The compass opens the home page in the default browser. Only the exact configured HTTPS site is displayed as the top-level page. External HTTPS links require a user click.

## Compare native builds

The command above uses [balanced optimization](../../../docs/tooling/cli.md#native-optimization). To keep each build in its own directory, run the following loop from the repository root.

```sh
for mode in size balanced speed; do
  out="examples/desktop/deepseek/target/macos/$mode"
  python3 sdk/macos/build.py examples/desktop/deepseek --name DeepSeek \
    --id dev.dotpanda.examples.deepseek --optimize "$mode" --out "$out"
  wc -c "$out/DeepSeek.app/Contents/MacOS/DeepSeek"
done
```

## Icon and tests

[AppIcon.png](AppIcon.png) is the [512 × 512 PNG](https://fe-static.deepseek.com/chat/icon-512.png) listed in the chat site's [Web App Manifest](https://fe-static.deepseek.com/chat/manifest.json). The icon and brand belong to DeepSeek. The build uses the local copy without contacting the site. The macOS bundle includes icon sizes from 16 × 16 through 512 × 512 pixels.

Run `panda verify examples/desktop/deepseek` for the application's offline tests and `panda verify sdk/gui` for the common GUI tests. See [macOS checks](../../../sdk/macos/README.md#checks) for native and live verification.
