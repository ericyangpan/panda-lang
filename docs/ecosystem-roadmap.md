# Panda ecosystem roadmap

This plan complements the [language milestones](roadmap.md) and the [1.0 design freeze](freeze-1.0.md). Priorities describe planned work. Release evidence and instructions for matching versions live in [ecosystem verification](tooling/ecosystem.md).

## Ownership

| Resource | Canonical source | Scope |
| --- | --- | --- |
| Language and compiler | [panda-prime/panda](https://github.com/panda-prime/panda) | Language contracts, CLI, LSP, SDK, conformance tests and compiler regression programs |
| Standard library reference | [panda-prime/website](https://github.com/panda-prime/website) under `examples/std/` | One runnable example per callable. The catalog supplies its signature. Host fixtures supply inputs and permissions. |
| Cookbook | Website under `examples/cookbook/` | One concrete task per stable URL, a short program, an invocation and an independently specified result |
| Editor integrations | [panda-prime/tooling](https://github.com/panda-prime/tooling) | Grammar, editor clients, packaging and compatibility checks |
| Standalone open-source projects | Proposed `panda-prime/examples` | Applications and libraries with their own manifests, lockfiles, tests, build instructions and supported platforms |

The [language profile](release-1.0.md) defines supported behavior. A Cookbook task demonstrates that behavior. Reference an existing API fixture by symbol whenever it already solves the task. A new composition owns one source file and one expectation. Both languages, Markdown, search and machine-readable data derive from those inputs. Link to complete projects at a tested revision. Keep compiler-specific regression cases in the compiler repository.

## Current priorities

| Priority | Deliverable | Acceptance criteria |
| --- | --- | --- |
| P0 | Matching releases | The installer, compiler, SDK, documentation, agent catalogs and compatible editor builds identify the same tested release. Verify the version index, API catalog and Cookbook after publication. |
| P0 | Cookbook and discovery | Cover the first 100 tasks in English and Chinese. Check and lint every program, execute it with explicit inputs and compare the result. Index each task in site search, the sitemap, Markdown and the agent catalogs. |
| P0 | Agent-facing CLI | Support offline API discovery, inspection, structured diagnostics, tests and review against a trusted baseline. Measure first-pass correctness, repair rounds, regressions and permission use on independent attempts. |
| P0 | Editor support | Keep highlighting and parsing aligned with released sources. Test completion, diagnostics and navigation with a matching language server. Preserve syntax highlighting on a version mismatch. |
| P1 | Installation and updates | Check clean installs, upgrades and rollback on each supported OS and CPU before advertising the corresponding download. Verify a fresh project outside the compiler checkout. |
| P1 | Browser examples | Keep the website demo lightweight. Prioritize running short examples, showing output or diagnostics, copying code and sharing stable links. |
| P1 | Optional agent skill | Compare the CLI alone, CLI with public docs, and CLI with docs plus a small skill using the [agent benchmark](tooling/agent-benchmark.md). Hold tasks, model, tools and budget constant. Record actual token use when available. Publish a skill only if the benefit justifies ongoing maintenance. |
| Deferred | MCP | Revisit when a measured workflow needs live editor state, a persistent semantic session or another capability that existing CLI commands cannot provide efficiently. |

## Cookbook growth and upgrades

Prioritize queries from real projects, failed searches, common diagnostics and agent mistakes. Track the share of tasks with a verified solution, stale links, first-attempt success and repair cost. Use the next coverage checkpoints of 300, 600 and 1,000 tasks for planning. Expand into data processing, interoperation, debugging and migrations as demand warrants. Each entry needs a distinct outcome. Translations and alternate search phrases count toward the same task.

The website's `npm run verify:cookbook` runs the published examples with the selected compiler. The full `panda verify-docs` and `--sync` checks include the Cookbook. Review expected results independently when behavior changes. A release candidate uses the [pinned companion revisions](../.github/ecosystem.json) and the [joint verification workflow](tooling/ecosystem.md#sources-and-checks). A website-only build checks recorded inputs without executing the compiler.

## Package distribution and independent projects

Keep prelude and `std.*` contracts in the standard library. The [SDK](../sdk/README.md) also ships optional, independently versioned packages such as CSV and Base64. The [experimental GUI](../sdk/gui/README.md) is a separate package with platform drivers. Vendor-specific clients such as an OpenAI client belong in independent packages.

Use local dependencies, pinned Git revisions and offline SDK packages during development. Create the proposed examples repository when complete projects need independent builds and ownership. Require a clean-checkout run, documented permissions, a license, a named maintainer and tests for each published project.

Reassess the public registry and the proposed `panda-prime/setup-panda` GitHub Action near 1.0 RC. The registry requires stable language and package contracts, tested dependency resolution and lockfiles, and real producers and consumers with independent release schedules. The Action requires versioned installation artifacts, verified digests and a tested host matrix. Neither is a prerequisite for the current Cookbook.
