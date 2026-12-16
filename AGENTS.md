# AGENTS.md

Notes for coding agents (and humans) working on sigc: a signal language compiler, backtester and runtime written in Rust, with an MCP server, a language server, Python bindings and a VS Code extension.

This file is for changing sigc. If you are an agent *using* sigc to research a strategy, read the skills in [`skills/`](skills/) (`sigc-research`, `sigc-write`, `sigc-review`) and [Coding agents](documentation/docs/integrations/agent-harnesses.md) instead.

## Commands

These match `.github/workflows/ci.yml`. Run them from the repo root.

```sh
cargo build --workspace --exclude pysigc       # build
cargo test --workspace --exclude pysigc        # all Rust tests
cargo test -p sigc --test leakage              # one test file
cargo test -p sig_runtime rigor                # tests whose name matches "rigor"
scripts/smoke.sh                               # CLI + MCP end-to-end smoke test (needs python3)
cargo fmt --all -- --check                     # format check
cargo clippy -p sig_mcp --all-targets --no-deps -- -D warnings   # strict lint for sig_mcp
cargo clippy --workspace --exclude pysigc --all-targets          # the other crates: report only, don't add warnings
```

`pysigc` is a PyO3 extension module. `cargo test` cannot link it, so it is excluded above and built with maturin instead:

```sh
uv venv --python 3.12 .venv && . .venv/bin/activate
uv pip install maturin pytest
maturin develop -m crates/pysigc/Cargo.toml
pytest -q crates/pysigc/tests
```

Minimum Rust version: 1.88 (`rust-version` in `crates/sig_mcp/Cargo.toml`; the `sigc` binary includes the MCP server by default). Edition 2021. Native build dependencies: a C compiler and CMake (`nng-sys`), and on Linux `pkg-config` and the OpenSSL headers (`openssl-sys`). Always pass `--exclude pysigc` (or `-p <crate>`) to workspace-wide cargo commands: building `pysigc` with cargo fails when the default `python3` is 3.13 or newer (PyO3 0.21 supports up to 3.12).

The workspace is large (polars, sqlx, object_store). A debug build with full debug info takes several GB under `target/`. CI sets `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0`; doing the same locally keeps `target/` to about 3.5 GB.

Trying the CLI:

```sh
cargo run -p sigc -- run examples/quickstart.sig
cargo run -p sigc -- compile examples/leaky/future_return.sig   # must fail: look-ahead bias
cargo run -p sigc -- explain examples/quickstart.sig            # print the IR graph
```

## Layout

- `crates/sig_types`: shared types: the IR (`Ir`, `IrNode`), the `Operator` enum (including `temporal_shift`, which drives look-ahead checks), `BacktestPlan`, errors.
- `crates/sig_compiler`: `parser.rs` (chumsky), `ast.rs`, `diagnostics.rs`, and `lib.rs`, which lowers the AST to IR, resolves user functions and macros, and does the look-ahead (`peek`) check.
- `crates/sig_runtime`: `engine.rs` executes IR nodes; `kernels.rs` and `simd_kernels.rs` hold operator implementations; `backtest.rs` turns weights and prices into returns and metrics; `rigor.rs` has PSR, DSR, haircuts, permutation test and PBO; `data.rs` loads CSV, Parquet, S3 and HTTP. `lib.rs` has `Runtime`, which ties these together. Many other modules (`alerts`, `scheduler`, `optimize`, ...) are not wired into the CLI.
- `crates/sig_cache`: content-addressed cache of compiled IR (sled + blake3).
- `crates/sigc`: the CLI (`src/main.rs`) and daemon (`src/daemon.rs`). Integration tests in `crates/sigc/tests/`.
- `crates/sig_lsp`: `sigc-lsp`, the language server.
- `crates/sig_mcp`: the MCP server behind `sigc mcp`. `src/session.rs` holds research sessions (trial ledger, sealed holdout; design in `docs/ai-native.md`). `assets/` holds copies of docs, sample data and strategies, embedded at build time.
- `crates/pysigc`: Python bindings (`src/lib.rs`), tests in `crates/pysigc/tests`.
- `editors/vscode`: the VS Code extension (TypeScript).
- `.claude-plugin/`, `.mcp.json`, `skills/`, `commands/`: the Claude Code plugin and its marketplace entry, also read by Codex. The skills are for agents *using* sigc; keep each `SKILL.md` short and point to the embedded references (`language_reference`, `explain_operator`) rather than copying them. `scripts/check-plugin.py` checks them in CI; `claude plugin validate .` checks them fully. The root `.mcp.json` also offers the `sigc` MCP server when you open this repository in Claude Code.
- `strategies/`: 23 example strategies by style. `examples/`: smaller examples, `examples/leaky/` (look-ahead test corpus), `examples/agents/` (MCP and Claude Agent SDK clients), `examples/notebooks/`, `examples/duckdb/`.
- `docs/`: Markdown reference (`language-reference.md`, `reference/operators-table.md`) and older guides. `documentation/`: the MkDocs site source (`documentation/docs/`) and its committed build (`documentation/site/`).
- `data/`, `docs/examples/data/`: small sample price panels used by tests and examples.

## Known problems that affect what you see

The compiler and runtime still disagree with the language in a few ways. Read these issues before changing anything in `sig_compiler` or `sig_runtime`, and don't write tests that pin the current, wrong behaviour:

- #26 user-defined macros are parsed but never expanded
- #28 secondary data sources have no availability date; they are used as of their `date` column
- #29 no transaction costs; costs, rebalancing schedules and benchmarks are compile errors

The backtester's evaluation rules (panel execution, asset order, ties, missing values) are in `documentation/docs/backtesting/index.md`; `crates/sigc/tests/panel.rs` pins the no-look-ahead and column-order properties.

Fixing #28 and #29 changes backtest results. How to handle that is being discussed in the RFC: https://github.com/esploro-group/sigc/discussions/16

## Conventions

- Tests with every change. New operators need a unit test in `sig_runtime`, an entry in `docs/reference/operators-table.md`, and a mapping in `func_to_operator` (`crates/sig_compiler/src/lib.rs`). New example strategies must compile (`crates/sigc/tests/strategies.rs`).
- After editing `docs/reference/operators-table.md`, `docs/language-reference.md`, `docs/examples/data/sample_prices.csv` or anything in `strategies/`, run `scripts/sync-mcp-assets.sh`. The `assets_match_repo` test in `crates/sig_mcp/tests/assets.rs` fails until you do.
- Errors use `sig_types::SigcError` in library crates; the CLI uses `anyhow`. Logging uses `tracing`: the CLI logs at `info` by default (`RUST_LOG=warn` or `--verbose` to change it); `sigc mcp` logs to stderr only, filtered by `SIGC_LOG`, because stdout carries JSON-RPC. Never print to stdout from code the MCP server calls.
- Tests must not need network access. Use the sample data in `docs/examples/data/` or `DataLoader::sample_prices`.
- No unverifiable numbers: don't add performance or backtest figures to docs unless they come from a run anyone can reproduce, with the dataset and command stated. Example strategies illustrate the language and are not investment advice; keep their wording descriptive.
- Spelling in docs is British English ("licence", "annualised").
- Small, focused commits with an imperative subject line.

## Do not touch

- `documentation/site/`: generated. Edit `documentation/docs/` and rebuild with `mkdocs build -f documentation/mkdocs.yml`.
- `crates/sig_mcp/assets/` and `crates/sig_mcp/src/library_index.rs`: generated by `scripts/sync-mcp-assets.sh`.
- `editors/vscode/node_modules/`, `editors/vscode/out/` and `editors/vscode/sigc-0.1.0.vsix`: build output (see #8 and #10).
- `.github/workflows/release.yml` and `mcp/server.json` unless the issue is about releases; they publish with maintainer credentials.
- `LICENSE-MIT`, `LICENSE-APACHE`, `SECURITY.md` and `CODE_OF_CONDUCT.md`.
- `Cargo.lock` beyond what your change needs.

## Picking work

- Issues labelled [`agent-ready`](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3Aagent-ready) name the files involved and list "Done when" criteria.
- All open work is on the roadmap board: https://github.com/orgs/esploro-group/projects/1
- Comment on the issue to claim it, keep the PR to one issue, and link it with `Fixes #N`.
- See `CONTRIBUTING.md` for the PR flow.
