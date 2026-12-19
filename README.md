# zoning

`zoning` is an import-topology gate for polyglot repositories. It is designed around two goals:

- **Declared architecture that cannot drift**: A package writes the shape it means to have in a
  `.zone` file beside its manifest, and `zoning` judges that contract against the real source
  import graph.
- **One shared policy engine, seven closed laws**: Zig, Python, Rust, TypeScript, JavaScript, and
  Swift each translate source references into the same located graph. The seven laws stay
  `std`-only, and every failure prints the exact remedy.

We built `zoning` because architecture rarely breaks in one big PR — it decays one "reasonable"
import at a time, weeks after the person who drew the boundary moved on. A README describing your
layers drifts the day nobody updates it; a `.zone` file fails the build the day it stops being
true.

| Folder | Contents |
| --- | --- |
| [`crates/zoning/`](crates/zoning/Cargo.toml) | The Rust library and static binary (installed as both `zone` and `zoning`) |
| [`editors/`](editors/README.md) | `.zone` language adapters for Cursor, VS Code, Zed, Vim, and Neovim |
| [`docs/`](docs/README.md) | Language-specific guides, including the [Rust topology guide](docs/rust.md) |
| [`tests/`](tests/fixtures/README.md) | Passing and failing fixture packages across supported languages |
| [`bench/`](bench/README.md) | Language-oracle correctness cases and rival comparisons |
| [`tools/`](tools/copyright/README.md) | Differential parity harness (`differential.py`) and copyright checks |
| [`assets/`](assets/README.md) | Monochrome SVG mark and terminal glyphs |

## Overview

`zoning` splits checking into five cohesive modules:

```text
  .zone contract ──▶ ordinance (parse & resolve workspaces)
                           │
  source tree    ──▶ survey (Zig, Python, Rust, TS/JS, Swift)
                           │
                           ▼
                         judge (7 std-only graph laws + variances)
                           │
                     ┌─────┴──────────────┐
                     ▼                    ▼
             report / explain / map     draft / lsp
```

Every language adapter owns only its source facts — package identity, target ownership, import
syntax, ambient standard-library names, and path resolution — and emits located local edges,
outside module names, and escapes. The judge never needs to know which language a package is
written in.

```
✗ zone [acme]: 310 files, 1436 imports, 2 violation(s), 3 allowed
src/core/parser/glean/check.zig:32:1: [zone] zone `parser` imports up into `query` (`core/query/query.zig`) — imports may only point down the stack
src/runtime/cold/emit/render.zig:31:1: [seal] reaches past the seal on `core/scan/` into `core/scan/simd.zig` — enter through `core/scan/scan.zig`

zone: Move the dependency down the stack, or ratify the edge with `variance zone … because "…"`.

seal: Re-export what the caller needs from the seal's entry file, or widen that seal's `open to` list.
```

Every failure closes with the remedy for its law — a gate that only complains is a gate someone
eventually silences. `zoning` reads source directly without building your code: Zig, Python,
TypeScript/JavaScript, and Swift need no external toolchain, while Rust queries offline
`cargo metadata` once per run and parses source with `syn`.

## Should You Be Using This?

The dividing line is whether your language already enforces boundaries at the grain you want:

- **Java** — [ArchUnit](https://www.archunit.org/) already enforces architectural rules over Java's
  package and class graph.
- **Go (when `internal/` is enough)** — `go vet` and `internal/` require nothing else to install.
- **Zig, Python, Rust, TypeScript/JavaScript, or Swift** — use `zoning` when you want enforceable
  layers, sealed module entry points, peer guest lists, cycle bans, and scoped external dependency
  grants inside a package or across a polyglot monorepo.
  ([import-linter](https://github.com/seddonym/import-linter) is also a solid option if you only
  govern Python.)

## The Language

A package opts in by placing `<name>.zone` (or a role name like `charter.zone` or `kernel.zone`)
at its root beside its manifest. A contract always opens with `package` or `workspace` so repo
sweeps ignore unrelated BIND DNS `.zone` files.

```
package acme {
    root     src
    language zig
    facade   root.zig
}

// Low to high. An import may only point down the page.
zones {
    portal   portal.zig
    assay    assay/**
    math     core/math/**
    parser   core/parser/**
    session  runtime/session/**
    ffi      surface/ffi/**
}

seal core/parser through parser.zig     // enter a deep module by its door
keep surface/api.zig to root.zig        // restrict who may reach a peer region

use build_options                       // outside imports allowed anywhere
use acme by ffi                         // outside imports scoped to specific zones

limit  reach to 5 hops
forbid cycles across directories

variance zone a.zig -> b.zig
    because "…and here is what would retire this"
```

### The seven laws

The vocabulary is closed on purpose so contracts stay readable instead of turning into ad-hoc
configs:

- **`zone`** — every non-facade file belongs to exactly one zone, and imports only point down.
- **`seal`** — outsiders enter a sealed directory through its declared entry file (or `open to`
  list), never by reaching past it into internals.
- **`keep`** — only named importers (plus insiders and directory siblings) may reach a kept region;
  `keep <subject> to nobody` forbids all outside callers.
- **`cycle`** — no import cycle may cross a directory boundary.
- **`reach`** — no import may climb more `../` (or logical `super`) hops than `limit reach` allows.
- **`escape`** — no relative import may climb out of the governed module root.
- **`use`** — external imports require a grant, optionally scoped to specific zones. Ambient
  standard-library modules are exempt per dialect; unused grants fail as stale.

### Workspaces & variances

- **Workspaces (`workspace { member ... }`)**: A parent `.zone` file can claim member packages and
  share `root`, `language`, `facade`, path-scoped `use`, and `limit reach` settings in one hop.
  A member's own declaration always wins, and file-level rules (`zones`, `seal`, `keep`,
  `variance`) stay local to each package.
- **Self-shrinking variances**: Every exception requires a `because` clause (supporting `\\` folded
  paragraphs). A variance that stops matching is a hard failure — paying down debt forces you to
  delete the exception so waiver lists shrink instead of turning into folklore. Run
  `zone verify --suggest` to draft stanzas for current violations without writing them.

### Languages

All six dialects share the exact same `.zone` syntax, seven laws, and reports:

- **Zig (`zig`)** — parses `@import` directly with zero toolchain, respects `build.zig.zon`
  vendored paths, and exempts `std`, `builtin`, and `root`.
- **Python (`python`)** — resolves dotted and relative imports directly against source with a fixed
  version-independent CPython standard-library set.
- **Rust (`rust`)** — supports Cargo editions 2018, 2021, and 2024 using offline `cargo metadata`
  and `syn` without compiling or running build scripts. Covers targets, `mod` ownership, inline
  modules, `#[path]`, re-exports, and macro-argument paths. See the [Rust guide](docs/rust.md).
- **TypeScript & JavaScript (`typescript`, `javascript`)** — parses `.ts`, `.tsx`, `.mts`, `.cts`,
  `.d.ts`, `.js`, `.jsx`, `.mjs`, and `.cjs` via `oxc_parser` (default `ts-oxc` feature) or the
  built-in zero-dependency lexer (`ts-lexer`). Reads `package.json` (`main`, `exports`, `imports`)
  and `tsconfig.json` (`extends`, `baseUrl`, `paths`), with a fixed Node 18–26 built-in set.
- **Swift (`swift`)** — governs SwiftPM (`Package.swift`), CocoaPods (`*.podspec`), and standalone
  trees. Cross-module `import`s map to `use` grants (keeping platform SDKs like `Foundation` and
  `AppKit` governable per zone), while intra-module cross-file symbol references map to `zones`,
  `seal`, `keep`, and `cycle`.

## Getting Started

Install the prebuilt static binary (both `zone` and `zoning` invoke the same executable):

```sh
cargo install zoning          # crates.io
uv tool install zoning        # PyPI (prebuilt wheel, no Rust toolchain needed)
pipx install zoning
```

### Adopt on an existing codebase

Don't hand-write your first contract from scratch — derive the topology your tree already obeys,
then tighten it intentionally:

```sh
zone list                                      # list every package, governed or not
zone draft . --write                           # emit a passing <name>.zone for today's graph
zone verify                                    # green on the first run
zone map                                       # draw the zone stack high to low
zone explain src/core/math/sqrt.zig            # inspect one file's zone, reach, and importers
zone explain src/core/math/sqrt.zig src/a.zig  # ask whether an import is legal before writing it
```

### CLI verbs & editors

- **Verbs**: `verify` (default), `status` (verify + zone census & burndown), `list`, `show`, `map`,
  `explain FILE | FROM TO`, `draft DIR`, `lsp --stdio`, and `setup status|run|repair|uninstall`.
- **Common flags**: `--package NAME`, `--under DIR`, `--root PATH`, `--language NAME`,
  `--complete`, `--write`, `--untracked`, `--suggest`, `--json`, `--no-color`.
- **Exit codes**: `0` clean, `1` violation or stale declaration, `2` malformed contract or CLI
  usage.
- **Editor support**: The same binary serves `.zone` diagnostics, hover, completion, navigation,
  formatting, semantic tokens, zone rename, and code actions over `zone lsp --stdio`. First
  interactive run installs adapters for Cursor, VS Code, Zed, Vim, and Neovim (disabled under `CI`
  or `ZONING_NO_SETUP=1`; manage explicitly with `zone setup`).

## Wiring It Into CI

Pin the binary version so a gate verdict never shifts without a commit, and pass `--complete` so
newly added packages cannot quietly escape governance:

```yaml
- name: Import topology
  run: uv run --no-project --with zoning==2.0.0 zone verify --complete
```

Or with a Rust toolchain already present in the job:

```yaml
- name: Import topology
  run: cargo install zoning --locked && zone verify --complete
```

Zig, Python, TypeScript/JavaScript, and Swift need no external toolchain in CI. Rust packages
additionally need Cargo available for offline `cargo metadata` (without compiling crates or running
build scripts).

## Build and Test

```sh
cargo build --release
cargo test --all-features
cargo clippy --all-targets --all-features
python3 bench/bench.py --only correctness --no-uv
```

`crates/zoning/tests/properties.rs` pairs generative tests with independent oracles — checking
iterative Tarjan SCC detection against an O(n³) fixed-point relaxation and validating `use` grants
against a hand-computed oracle. `tools/differential.py` mutates real contracts to verify parity
against the original Python implementation.

## Ideas & Prior Art

`zoning` builds on established architecture, static-analysis, and graph-algorithm work:

- **Deep modules & explicit boundaries**: John Ousterhout's *A Philosophy of Software Design* (the
  motivating model behind `seal`), alongside [ArchUnit](https://www.archunit.org/),
  [import-linter](https://github.com/seddonym/import-linter), Go's `internal/` rule,
  [ArchUnitRust](https://github.com/dragonsec-ai/ArchUnitRust),
  [cargo-modules](https://github.com/regexident/cargo-modules),
  [ArchTest](https://github.com/tdymel/arch_test), and
  [cargo-deny](https://embarkstudios.github.io/cargo-deny/).
- **Algorithms & specifications**: Iterative Tarjan strongly-connected-components detection
  (R. Tarjan, *SIAM J. Comput.* 1972) for `cycle`, and CPython's
  `glob.translate(..., recursive=True, include_hidden=True)` semantics for `.zone` globs.
- **Boundary-scoped parsers**: Structured syntax and protocol parsing delegated to `syn`,
  `oxc_parser`, `toml`, and `lsp-server`, keeping the seven graph laws `std`-only.

See [`NOTICE`](NOTICE) and [`docs/rust.md`](docs/rust.md) for full attributions and design
trade-offs.

## Support & License

Report bugs or wrong verdicts with the `.zone` contract and CLI output on the
[issue tracker](https://github.com/The-Billy-Company/zoning/issues). Report security issues
privately to <griffin@billylives.com> (see [`SECURITY.md`](SECURITY.md)).

Licensed under [Apache-2.0](LICENSE). Built at [The Billy Company](https://billylives.com).
