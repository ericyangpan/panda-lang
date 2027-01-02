# A verified Panda ecosystem

**One release, one verified ecosystem.** One candidate pairs the compiler with the exact documentation, examples and editor builds tested against it. The development channel makes no stable compatibility promise. A successful check does not publish anything.

## Find the matching version

Run `panda --version` and `panda capabilities --json` with the executable used by the workspace. The `compiler` field identifies the language version. The numeric `version` field identifies the JSON schema. For a preview, also compare the contracts a program uses. Two different commits can have the same version.

The [documentation index](https://dotpanda.dev/versions.json) lists editions and their page paths. Choose the entry matching the local compiler. Keep its `path` for both languages, Markdown, search, browser examples, `capabilities.json`, `std/examples.json`, `llms.txt` and `llms-full.txt`. The `next` path follows the latest preview. A null `default` indicates that the site has no stable edition selected. If there is no match, rely on [local queries](agent-interface.md#query-the-local-compiler).

The [preview manifest](https://dotpanda.dev/ecosystem.json) describes the current build. Verify `compilerVersion` before using its commit or kit digests. The [installer](installation.md) accepts the SHA-256 of a complete kit, not the compiler executable. An editor bundle has an independent version. VS Code and Neovim use [LSP initialization](editor.md) to check the actual server before sending documents. They retain syntax highlighting when the compiler is incompatible.

## Sources and checks

| Source | What it owns |
| --- | --- |
| Compiler | Source semantics, SDK, language inventory, API contracts and executable regression tests |
| [Website](https://github.com/panda-prime/website) | Bilingual explanations, example programs and independently authored expectations |
| [Tooling](https://github.com/panda-prime/tooling) | Grammar rules, clients and extension packaging |
| [Companion pins](../../.github/ecosystem.json) | The exact two companion commits and the original website commit and tree digest of each retained edition |

The compiler commit is the current Git HEAD. A manual `all` run of the [CI workflow](../../.github/workflows/ci.yml) selects the same three revisions for every host. The [joint check](../../.github/workflows/ecosystem.yml) requires all three host suites and the minimum Rust check to succeed in that run. Only this mode produces the combined candidate.

| Trigger or manual `scope` | Checks |
| --- | --- |
| Pull request or `macos` | Formatting, Clippy and debug tests on macOS with the system toolchain |
| `macos-kit` | Full macOS suite with embedded LLVM, LLD and the offline GUI application |
| `windows-linux` | Full Windows and Linux suites and minimum Rust |
| `windows` or `linux` | The selected host suite, including minimum Rust for Linux |
| `all` | All host suites, minimum Rust and joint verification |

Direct pushes have no separate CI trigger. A newer revision of the same pull request cancels its superseded macOS development check. To check both other platforms for a specific branch, select **Actions → CI → Run workflow** and choose `windows-linux`. The individual host jobs produce their own evidence. Artifacts from different runs cannot be combined into a verified candidate.

Use trusted sibling checkouts named `panda-lang`, `panda-lang-website` and `panda-lang-tooling`. Install Node.js 24, npm, Python 3.9 or newer, Rust and a C compiler. The commands below run from the compiler repository on macOS or Linux. The website checkout needs the pinned historical commits. Check the pins before running any code from other repositories.

The guide checks build and run native examples on the machine assembling the site. On Linux the [native driver](../compiler/llvm.md) needs `opt` and `llc` from LLVM 15 or newer on `PATH`. The commands below use the LLVM tools supplied by rustup.

```sh
if [ "$(uname -s)" = Linux ]; then
  rustup component add llvm-tools
  export PATH="$(dirname "$(rustc --print target-libdir)")/bin:$PATH"
fi
python3 tools/ecosystem.py pins
(cd ../panda-lang-tooling && npm ci && npm run setup)
(cd ../panda-lang-website && npm ci && npm test)
python3 tools/check-docs.py --strict
```

Strict verification requires distinct, clean checkouts. It checks their revisions before and after running compiler, editor and website tests. It writes `target/docs-verification.json` only on success. Use `python3 tools/check-docs.py --sync` in development to refresh generated files separately. Review the diffs and supply translations, examples and expected results explicitly. A sync run cannot supply a strict receipt. Updating the companion pins requires reviewed full commit IDs. The user command `panda verify` needs neither companion checkout.

## Rehearse a candidate

The [release corpus](../../tools/check-release.py) uses a second build from an independent checkout of the same commit. A host check creates a kit, installs it into a temporary prefix, checks the license, verifies a new application and runs the square and integer midpoint examples. Use fresh output paths for each attempt.

```sh
if [ "$(uname -s)" = Darwin ]; then
  python3 tools/build-llvm.py
  export PANDA_LLVM_DIR="$PWD/target/llvm/21.1.8"
fi
python3 tools/distribute.py build
git worktree add --detach target/seed-source HEAD
python3 target/seed-source/tools/distribute.py build --install target/seed --target-dir target/seed-build
python3 tools/ecosystem.py host --panda target/release/panda \
  --reference target/seed/bin/panda --output target/host
python3 tools/ecosystem.py assemble --local --host target/host --output target/rehearsal
python3 tools/ecosystem.py check --local target/rehearsal
python3 tools/test-ecosystem.py --local target/rehearsal
```

Local rehearsals include one host and cannot be deployed. Full assembly omits `--local` and takes one `--host` directory per operating system. A complete candidate requires macOS, Linux and Windows. Each report has to cover every expected run, Wasm module, `.pandai` and `.pandao` file. Portable digests must agree. Native binaries have separate digests. The machine assembling the site must use the same compiler bytes that passed installation on its host.

## Verify a delivery

The trusted CI artifact contains four directories.

| Directory | Contents |
| --- | --- |
| `kits/` | One checked ZIP per host, with a stable installation path for upgrades and rollback |
| `editors/` | The VSIX, JetBrains TextMate bundle, native Neovim parser for the assembly host and Zed extension with a pinned public grammar |
| `evidence/` | Host reports, strict documentation receipt and editor packaging checks |
| `site/` | Exact assets for deployment, historical editions, version index and `ecosystem.json` |

At the tested compiler commit, run `python3 tools/ecosystem.py check /path/to/candidate` on the extracted artifact. The [candidate verifier](../../tools/ecosystem.py) recomputes the manifest. A directory digest covers sorted relative file paths and their SHA-256 digests. The site digest excludes the manifest itself. The checks bind the files to trusted CI evidence. They cannot authenticate files received from an unknown distributor.

Deployment uses the matching website checkout and serves only `site/`. It runs the cross-platform check again without regenerating any pages. Old editions are reconstructed from their original website commits and checked against the accepted tree digests. Preserve the previous trusted artifact and matching checkouts for rollback. Publishing a language release, creating tags and listing extensions in a marketplace are separate decisions.
