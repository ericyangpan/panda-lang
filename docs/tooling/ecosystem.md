# A verified Panda ecosystem

**One release, one verified ecosystem.** One candidate pairs the compiler with the exact documentation, examples and editor builds tested against it. The development channel makes no stable compatibility promise. A successful check does not publish anything.

## Find the matching version

Run `panda --version` and `panda capabilities --json` with the executable used by the workspace. The `compiler` field identifies the language version. The numeric `version` field identifies the JSON schema. For a preview, also compare the contracts a program uses. Two different commits can have the same version.

The [documentation index](https://dotpanda.dev/versions.json) lists editions and their page paths. Choose the entry matching the local compiler. Keep its `path` for both languages, Markdown, search, browser examples, `capabilities.json`, `std/examples.json`, `llms.txt` and `llms-full.txt`. The `next` path follows the latest preview. A null `default` indicates that the site has no stable edition selected. If there is no match, rely on [local queries](agent-interface.md#query-the-local-compiler).

The [website record](https://dotpanda.dev/site.json) names the deployed website. Use `previewSources.compiler` to select the source behind the documented contracts. A joint candidate supplies the three revisions from its verified manifest. An independent preview supplies them from its strict documentation check. The [compiler manifest](https://dotpanda.dev/ecosystem.json) describes the last joint candidate deployed to the site. Check `compilerVersion` and the exact kit digest before relying on it. The macOS package, a source tag and a preview may share a version while accepting different programs. The [installer](installation.md) accepts the SHA-256 of a complete kit, not the compiler executable. An editor bundle has an independent version. VS Code and Neovim use [LSP initialization](editor.md) to check the actual server before sending documents. They retain syntax highlighting when the compiler is incompatible.

## Change impact

**Verify the impact. Minimize the work.** The [Panda planner](../../tools/change_impact.panda) classifies changed paths and selects development and grammar checks. Its [Python host](../../tools/change_impact.py) reads Git paths, checks kit resources in CI and writes the two job outputs. Combine rows for changes that cross boundaries. The exported contract and runnable examples determine which repositories need edits.

Put `panda` on `PATH` or set `PANDA` to its executable. Run `python3 tools/change_impact.py` for tracked and untracked edits, or `python3 tools/change_impact.py --base origin/main --head HEAD` to compare commits. To exercise the policy directly, send a JSON array of repository-relative paths to the planner.

```sh
printf '%s\n' '["docs/guide.md","src/parser.rs"]' | panda run tools/change_impact.panda
```

The two Linux planning jobs share a [setup action](../../.github/actions/setup-panda/action.yml) that installs a released Linux x86-64 kit in the runner temporary directory. The version and archive SHA-256 are pinned together. The installer checks the digest, target and inventory before the action checks `panda --version`. This step needs neither a source build of the compiler nor a separate Wasm file or Node.js host. A failed installation or invalid response stops the job. Keep the planner compatible with both the pinned release and the compiler under development. Update the pin independently when a newer release is needed.

| Changed behavior | Check in the compiler repository | Review in the companions |
| --- | --- | --- |
| Syntax, labels, operators, literals | Lexer, parser, AST, diagnostics, formatter, name resolution, type checker, migrations and generated project templates. Cover legal and rejected forms. | Both language guides, browser examples, Tree-sitter grammar, generated parser, corpus and highlighting. A familiar token can take on new syntax without changing the vocabulary. |
| Standard library or a public contract | Implementation, exported signatures, labels, defaults, failures, effects, costs, inference, serialized interfaces and compatibility reports. Run `cargo test --locked -q --test catalog`. | Catalog, bilingual descriptions, examples, expected outputs, Cookbook references, hover and completion. Regenerate the editor inventory when its inputs change. |
| CLI, diagnostics, project metadata or LSP | JSON schemas, diagnostic ranges, query responses, action safety, protocol tests and agent benchmarks. | Commands, agent reference, guide fixtures and clients that consume the changed fields. |
| Evaluation, ownership, Wasm, native code or ABI | Cross-host results, failure paths, allocation behavior, FFI plans, generated bindings, SDK locks and independent rebuilds. | Rebuild affected browser modules. Update explanations and samples when observable behavior changes. Select the affected platforms. |
| A program, benchmark or SDK package | `panda verify` on the affected projects, their dependent lockfiles, fixtures and expected results. | Review reused samples and parser coverage. Check the actual downloadable installer when published example sources change. |
| Prose, translation, website UI or editor packaging | Check links and offline guide resources. Change companion pins when selecting new inputs for a compiler candidate. | Test the owning repository. Keep translations and Markdown aligned. Test the affected bundles or site sections. |
| Version, distribution or delivery | Version sources, lockfiles, offline kit contents, minimum toolchain, archive pins, installation and rollback. | Preview receipts, release baseline, installer digest, edition registry, editor handshake and packaging. Require a joint candidate for cross-platform evidence. |

An internal optimization with unchanged contracts can leave both companions untouched. A parameter syntax change can affect all three even when the version string and reserved words stay fixed. Keep expected outputs independent of observed compiler output.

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
| Pull request | Check the change scope and offline kit inputs. Run macOS development checks when the change goes beyond guide text. |
| Push to `main` | Check scope against the last passing [development report](../../.github/workflows/progress.yml). For development changes run Linux conformance, API examples, Cookbook, tooling, SDK checks and coverage. |
| `macos` | Formatting, Clippy, debug tests, contract comparison and grammar checks with the development toolchain |
| `macos-kit` | Full macOS suite with embedded LLVM, LLD and the offline GUI application |
| `windows-linux` | Full Windows and Linux suites and minimum Rust |
| `windows` or `linux` | The selected host suite, including minimum Rust for Linux |
| `all` | All host suites, minimum Rust and joint verification |

Only a nonempty change confined to `README.md` and Markdown under `docs/` can skip compilation. The conformance index and both roadmap files feed the dashboard and still trigger development checks. Renames include both paths. An unavailable comparison, a missing or incomplete dashboard report, or an unrelated baseline triggers development checks. A guide-only push leaves the last measured commit visible. It cannot claim passing tests or coverage for a different revision. Manual runs always exercise their selected scope.

Development checks compare the complete compiler catalog, editor language inventory, TextMate grammars and archive pins. Changes to syntax, the standard library, Panda source files, companion pins or unknown paths also run the Tree-sitter corpus and parse the compiler and website examples. A newer pull request revision cancels its superseded macOS check. The dashboard records Linux results after a push. A green dashboard alone cannot authorize a release.

Use **Actions → CI → Run workflow** for a platform milestone. Select `all` for a joint candidate. The archive check runs before the three host builds. Artifacts from different runs cannot be combined into a verified candidate. Website and tooling pushes also run standalone workflows in their own repositories.

Use trusted sibling checkouts named `panda`, `website` and `tooling`. Install Node.js 24, npm, Python 3.9 or newer, Rust and a C compiler. The commands below run from the compiler repository on macOS or Linux. The website checkout needs the pinned historical commits. Check the pins before running any code from other repositories.

The guide checks build and run native examples on the machine assembling the site. On Linux the [native driver](../compiler/llvm.md) needs `opt` and `llc` from LLVM 15 or newer on `PATH`. The commands below use the LLVM tools supplied by rustup.

```sh
if [ "$(uname -s)" = Linux ]; then
  rustup component add llvm-tools
  export PATH="$(dirname "$(rustc --print target-libdir)")/bin:$PATH"
fi
python3 tools/ecosystem.py pins
cargo build --locked
python3 tools/ecosystem.py inputs --website ../website --tooling ../tooling --panda target/debug/panda
(cd ../tooling && npm ci && npm run setup)
(cd ../website && npm ci && npm test)
python3 tools/check-docs.py --strict
```

Strict verification requires distinct, clean checkouts. It checks their revisions before and after running compiler, editor and website tests. It writes `target/docs-verification.json` only on success. Use `python3 tools/check-docs.py --sync` in development to refresh generated files separately. Review the diffs and supply translations, examples and expected results explicitly. A sync run cannot supply a strict receipt. Updating the companion pins requires reviewed full commit IDs. The user command `panda verify` needs neither companion checkout.

## Coordinate a preview

The `inputs` check uses clean, pinned companions and an existing compiler. It compares public contracts and retained editions without building kits. For a new combination, verify the reviewed source checkouts with `tools/check-docs.py --strict` before updating the pins.

- The website stores the exact installer digest and compatibility of demo, API and Cookbook programs. For changed sample sources or an installer, run `node scripts/installer-compatibility.js /path/to/Panda.pkg --write` on macOS in the website checkout. It checks each distinct program with the packaged compiler. The packaging gate compares the saved fingerprints on every platform.
- For an existing independent preview, run `npm run package:site -- --pin-preview /path/to/docs-verification.json` in the clean website checkout that passed strict verification. Review and commit the metadata separately, then run `npm run package:site`. The preview references the tested content commit. The final website commit also contains its receipt.
- Push the reviewed companion commits before pushing compiler pins that reference them. The compiler pins the exact final website and tooling commits. For each retained archive, the website commit and digest must match the published edition. The website's `release/archives.json` stores the final published commit and tree digest for every retired edition, including independent previews. Before advancing the version, compare the retiring website commit and digest against the deployed `/site.json` and rebuild that exact tree. For a localized archive, `release/edition-upgrades.json` binds the original source digest to the published tree. Both digests must match their respective builds.
- Run `tools/ecosystem.py inputs` against the selected revisions. A source preview keeps the published compiler manifest, version tags, installer and editor listings intact. Deployment requires its own decision.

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
