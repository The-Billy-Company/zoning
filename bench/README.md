# Benchmarks & Oracles

Race `zoning` against the Python import-topology tools people already use (`import-linter` and
`tach`), verify language-spec correctness, and compare Zig cycle detection against `zig` itself.

```sh
cargo build --release                     # release binary required; debug builds are refused
python3 bench/bench.py                    # run all three rungs
python3 bench/bench.py --only correctness # language oracle only; no rivals or downloads needed
python3 bench/bench.py --json             # single JSON report for scripts
```

| Rung | Question | Gates? |
| --- | --- | --- |
| `correctness` | On cases the language reference decides, who is right? | Yes, on `zoning` |
| `speed` | Same layered package, same rule, three tools — how long? | No |
| `compiler` | Zig has no rival; does `zig build-obj` catch a cycle? | Yes, on `zoning` |

## What Can Fail

Only a case where `zoning` misses a verdict the language specification requires. Rival
disagreements are reported and never fatal, and speed never gates because a laptop under load is
not evidence. A benchmark that breaks when a rival ships a release is a benchmark someone
eventually deletes.

## Honest Verdicts

[`rivals.py`](rivals.py) never scores a tool that **failed to run** as a tool that **found a
violation**, even though both exit non-zero. Missing interpreters, moved flags, and broken configs
are classified as `error` with the tool's first output line.

To catch missing-tool shims that exit `1` without crashing, every tool must print a version
containing a digit **inside the tree it is about to judge** (since shims resolve per directory).
Anything that will not identify itself is dropped or marked `error` without hardcoding a list of
launchers. When a rival cannot express a rule at all, [`oracle.py`](oracle.py) reports `n/a`
rather than a disagreement — see [`cases/README.md`](cases/README.md).

## Clean Speed Corpus

[`corpus.py`](corpus.py) generates a synthetic layered Python package in a temporary directory
(`--zones`, `--modules`) and writes the exact same downward-only rule as a `.zone` contract, an
`.importlinter` layers contract, and `tach.toml` explicit dependencies.

The corpus intentionally has **no violations**. A dirty tree only measures how fast a tool can
short-circuit on the first error; a clean graph forces every tool to read every file and resolve
every edge — the honest worst case and the path CI pays on every green run. Each tool gets one
untimed warm-up followed by `--reps` timed runs (best wins), including interpreter startup. Rivals
resolve from `PATH` first so their numbers carry no wrapper; `uv` fallbacks are flagged in the
output.

## Zig Compiler Comparison

[`compiler.py`](compiler.py) reuses [`tests/fixtures/fail/knot`](../tests/fixtures/fail/knot) — a
real cross-directory cycle already judged by the Rust suite — and runs both `zone verify` and
`zig build-obj`. Because Zig's semantic analysis is lazy and future releases may change behavior,
the compiler is recorded as `quiet` or `complained` and never gated; `quiet` is not spelled
`clean` because compiling a tree is not an architectural verdict.

## Adding an Oracle Case

Add a directory under [`cases/`](cases/README.md) with a `case.json` and a `tree/`. Expectations
must cite the language specification in `spec`, never our own output — a case captured from today's
behavior can never catch us being wrong tomorrow.
