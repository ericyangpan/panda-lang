# Panda language server

Associate `.panda` files with the `panda` language ID. Set the server command to `panda lsp`. The server accepts `--stdio` and uses standard input and output with `Content-Length` headers. It supports local `file:` URIs and UTF-16 positions. The client owns the editor buffer and applies any requested formatting edits.

The `initialize` response identifies the running compiler. `result.serverInfo.name` is `panda` and `result.serverInfo.version` is the version number printed by `panda --version`. No Panda-specific initialization options are required. Read `result.capabilities` to discover supported features, then send the `initialized` notification.

| Client operation | Result |
| --- | --- |
| Open, change, save or close a document | Diagnostics for the open files in the package. Both full replacements and incremental changes are supported. Stale versions are ignored. Closing a document clears its diagnostics and restores the on-disk revision for remaining analyses. |
| Hover | A resolved signature with its `##` documentation or a standard library contract. |
| Definition and references | The declaration and resolved uses of a project or script symbol. The reference request honors `includeDeclaration`. |
| Document symbols | Top-level declarations and methods from this file. |
| Semantic tokens | Resolved names in the open file, including declarations, imported symbols and built-in methods. |
| Completion | Names in the current module, imports and prelude. Standard module members remain available while typing an incomplete qualified name. For an imported project module or dependency, a partial name such as `hex.In` offers visible members and enum variants when the rest of the project resolves. The server inserts identifiers only. |
| Formatting | A whole-document text edit using the same layout rules as `panda fmt`. A canonical file or a syntax error yields no edits. |

A file under `src/` uses the enclosing `Panda.toml` and all open source revisions in that package. Other files use the script rules. The compiler analyzes snapshots in memory. It does not run an application, generator or test, refresh the lockfile or write source. A diagnostic carries the original [structured report item](agent-interface.md#json-schemas) in `data`, including UTF-8 byte offsets. Its LSP `range` uses UTF-16 code units.

For collection, text and option methods the checker identifies the receiver in the current buffer. Typing `counts.` after `let counts = Map[String, Int]()` offers `keys` and `values`. A writable binding also offers `set!`. Completion shows names only. Hover shows signatures from [the capability catalog](agent-interface.md), including the byte-specific forms of `get` and `set!`. References distinguish `String.contains?`, `Array.contains?`, `Map.contains?` and user declarations. Built-in methods have no application definition location.

Use `textDocument/semanticTokens/full` to overlay the editor's syntax highlighting. Decode UTF-16 positions and lengths using the legend returned by `initialize`. Constants carry the `readonly` modifier. Standard module references and built-in methods carry `defaultLibrary`. When incomplete syntax prevents resolution, the server returns an empty token list and the editor's syntax highlighting remains available.

When `capabilities.experimental.pandaStandardCallsProvider` is true, send `panda/standardCalls` with `{"textDocument":{"uri":"file:///path/to/example.panda"}}` for an open document. Each result in the array has a `name` from `panda capabilities --json` and a UTF-16 `range` covering the called name. Results are in source order. For example, a call to `items.get(0)` on an array reports `Array.get`. An import alone or a user-defined method named `get` does not count. An unchecked snapshot returns an empty array. Check diagnostics separately.

Navigation covers indexed declarations and built-in calls. Local variable navigation and general expression inspection are unavailable. Invalid syntax can prevent indexing. Requests are serialized and analysis is recomputed for the current snapshot. Messages are limited to 8 KiB of headers and a 32 MiB body. Use `shutdown` followed by `exit` for an orderly stop.

The [protocol tests](../../tests/projects/editor.rs) exercise the installed command shape, cross-file overlays, Unicode edits and read-only behavior.
