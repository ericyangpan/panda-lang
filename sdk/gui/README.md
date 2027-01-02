# Panda GUI

The experimental `gui` package defines a window, a WebView and a main-thread event loop in Panda. Applications import the shared package and declare `uses Native`. The first [platform driver](../macos/README.md) runs on macOS 13 or newer. Windows and Linux can check and test Panda code without a display. They do not yet provide a window driver.

```panda
use gui

fn main()
  fails gui.Error
  uses Native

  let window = gui.Window(title: "Reader")
  let view = gui.WebView(host: "example.org")
  try do gui.run(window, content: view)
```

The [DeepSeek example](../../examples/desktop/deepseek/README.md) includes a [manifest](../../examples/desktop/deepseek/Panda.toml) and lockfile. The application depends on `gui` by relative path. The separate [window driver plan](../window_driver/Panda.pandao) specifies the platform operations.

## Window and content

| Setting | Meaning |
| --- | --- |
| `Window.title` | Nonblank window title of at most 256 UTF-8 bytes. |
| `width` and `height` | Initial size in logical points, 1140 by 800 by default. |
| `min_width` and `min_height` | Minimum size, 600 by 440 by default. Widths range from 320 through 8192 and heights from 240 through 8192. Minimums must fit the initial size. |
| `WebView.host` | One lowercase ASCII DNS name. The initial location is its HTTPS root. |
| `external_links` | Defaults to false. When enabled, a user-activated top-level link may open another HTTPS domain in the system browser. |

[WebView.decide](src/navigation.panda) is a pure function of the view and a `Navigation` event. It accepts the exact configured host on HTTPS without credentials or a nondefault port. A same-site popup loads in the current view. Other automatic navigations are blocked. The driver supplies only scheme, host, port, credential presence, direct user activation and popup status. The platform retains the request, including its path, query, fragment and any browser state. A zero port indicates an omitted port. An explicit zero is rejected by the driver.

## Runtime

The [Panda loop](src/events.panda) opens the window, requests the home page, waits for each event and applies a command or navigation decision. It exits on close. The [precompiled bridge](../llvm/window.c) passes bounded UTF-8 strings and integers to the platform driver. The application entry, loop and driver share one executable. The operating system may use separate processes for web content.

`panda build --target native --host gui --locked` selects the linked GUI driver for a project. The entry must have only the Native effect and reach exactly the checked `open`, `poll` and `apply` operations of the pinned binding. An ordinary native CLI build uses the [process adapter contract](../../docs/compiler/foreign-bindings.md) and returns `NativeError` without a grant. GUI selection is explicit. A GUI application cannot select an executable adapter with command-line arguments.

The [event tests](src/events_test.panda) and [navigation tests](src/navigation_test.panda) share private declarations with their module. Run `panda verify sdk/gui` and `panda verify examples/desktop/deepseek` from the repository root for portable tests. The [macOS checks](../macos/README.md#checks) also exercise bundling, URL projection and the native application.
