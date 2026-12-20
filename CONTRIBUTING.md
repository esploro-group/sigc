# Contributing to sigc

Thanks for helping. sigc is a Rust workspace (compiler, runtime, CLI, language
server, MCP server, Python bindings) plus a VS Code extension and an MkDocs
site. Bug reports, operator implementations, example strategies and doc fixes
are all welcome.

For anything larger than a bug fix, please open an
[issue](https://github.com/esploro-group/sigc/issues) first so we
can agree on the approach before you write code.

## Finding and claiming an issue

- All open work is on the [roadmap board](https://github.com/orgs/esploro-group/projects/1),
  with a priority and a rough size.
- [`good first issue`](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
  issues are small and self-contained. [`agent-ready`](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3Aagent-ready)
  issues name the files involved and list "Done when" criteria.
  [`domain-review`](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3Adomain-review)
  issues ask for a check by someone with quant or risk experience and need no code, and
  [`research`](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3Aresearch)
  issues are open questions where a notebook, benchmark or write-up is a contribution.
- To claim an issue, comment on it saying you are working on it. If nobody has
  claimed it, it is yours; there is no need to wait for a reply. If you stop,
  say so in a comment so someone else can pick it up. An issue with no update for
  two weeks can be picked up by someone else.
- Keep each pull request to one issue and link it with `Fixes #N`.
- Questions are welcome in the
  [Q&A discussions](https://github.com/esploro-group/sigc/discussions/categories/q-a).

[AGENTS.md](AGENTS.md) has the layout, commands and conventions in one place,
for people and coding agents alike.

## Development setup

You need a recent stable Rust toolchain (the MCP server needs Rust 1.88 or
newer), a C compiler, CMake, and on Linux `pkg-config` and the OpenSSL
headers (`sudo apt install build-essential cmake pkg-config libssl-dev` on
Debian and Ubuntu). For the Python bindings you also need Python 3.9 to 3.12
with [maturin](https://www.maturin.rs/).

```bash
git clone https://github.com/esploro-group/sigc.git
cd sigc
cargo build --workspace --exclude pysigc
cargo test --workspace --exclude pysigc
```

Leave out `pysigc` as shown: a plain `cargo build` also builds the Python
bindings, which fails if your default `python3` is 3.13 or newer. Set
`CARGO_PROFILE_DEV_DEBUG=0` to keep `target/` to about 3.5 GB.

Run the same checks CI runs before you push:

```bash
cargo fmt --all -- --check
cargo clippy -p sig_mcp --all-targets --no-deps -- -D warnings   # new code: no warnings
cargo clippy --workspace --exclude pysigc --all-targets  # older crates: don't add new warnings
cargo test --workspace --exclude pysigc
cargo deny check            # licences, advisories and duplicate crates (deny.toml)
scripts/smoke.sh            # CLI + MCP end-to-end smoke test
```

`cargo deny check` needs [cargo-deny](https://embarkstudios.github.io/cargo-deny/)
once: `cargo install cargo-deny --locked`. The policy lives in `deny.toml` and CI runs
it on every pull request and weekly. If a dependency needs a licence that is not on the
allowed list, add a per-crate exception there with a reason instead of widening the
list, and give the advisory you are accepting an entry in `[advisories] ignore`.

`pysigc` is a PyO3 extension module, so it is built and tested with maturin
rather than plain `cargo test`:

```bash
uv venv --python 3.12 .venv && . .venv/bin/activate
uv pip install maturin pytest
maturin develop -m crates/pysigc/Cargo.toml
pytest crates/pysigc/tests
```

## Where things live

| Path | What |
|------|------|
| `crates/sig_compiler` | Parser, type checker, look-ahead (temporal) checks, IR lowering |
| `crates/sig_runtime` | Operators, backtester, data loaders, production features |
| `crates/sig_types` | Shared IR and error types |
| `crates/sig_cache` | Content-addressed cache (sled + blake3) |
| `crates/sigc` | The `sigc` CLI and daemon |
| `crates/sig_lsp` | `sigc-lsp`, the language server |
| `crates/sig_mcp` | The MCP server behind `sigc mcp` |
| `crates/pysigc` | Python bindings |
| `editors/vscode` | VS Code extension |
| `strategies/`, `examples/` | Example `.sig` programs (all compiled in tests) |
| `documentation/` | MkDocs source for docs.esploro.group/sigc |

## Conventions

- **Tests with every change.** New operators need a unit test in
  `sig_runtime` and an entry in `docs/reference/operators-table.md`. New
  example strategies must compile (`crates/sigc/tests/strategies.rs`).
- **MCP assets.** The MCP server embeds copies of the operator table,
  language reference, sample data and the strategy library. After editing any
  of those, run `scripts/sync-mcp-assets.sh`; the `assets_match_repo` test
  fails until you do.
- **No unverifiable numbers.** Docs and READMEs must not quote performance or
  backtest figures unless they come from a run you can reproduce, with the
  dataset and command stated.
- **Not investment advice.** Example strategies illustrate the language. Keep
  wording descriptive ("ranks stocks by 12-month return"), not promotional.
- **Commits.** Small, focused commits with an imperative subject line
  ("Add ts_skew operator"), and a body that explains why.

## Documentation

The docs site is built with MkDocs Material from `documentation/`:

```bash
uv run --with mkdocs-material mkdocs serve -f documentation/mkdocs.yml
```

The built site in `documentation/site/` is committed. If you change pages
under `documentation/docs/`, rebuild it with
`mkdocs build -f documentation/mkdocs.yml` and commit the result.

## Credit, and getting hired

- Every merged pull request puts you on this project's contributor wall and the [org wall](https://github.com/esploro-group), and you are credited by GitHub handle in the release notes.
- An [`integration` issue](https://github.com/search?q=org%3Aesploro-group+is%3Aissue+is%3Aopen+label%3Aintegration&type=issues) credits you on the walls of both projects it connects, and a no-code [`listing` issue](https://github.com/search?q=org%3Aesploro-group+is%3Aissue+is%3Aopen+label%3Alisting&type=issues) credits you once the list merges your entry. See [ways to contribute](https://github.com/esploro-group/.github/blob/main/notes/contributing-paths.md).
- Once you have a merged contribution, a complete GitHub profile and your own profile picture, add yourself to **[Esploro talent](https://github.com/esploro-group/talent)**, the hub where organisations find people for the new era of financial work. Your page links your merged pull requests as proof of work.

Contributions stay volunteer. Esploro doesn't broker work or take fees; organisations contact you directly.

## Licence

By contributing you agree that your contributions are dual-licensed under the
MIT and Apache-2.0 licences, the same terms as the project (see
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE)).

## Conduct and security

Please follow the [code of conduct](CODE_OF_CONDUCT.md). Report security
issues privately as described in [SECURITY.md](SECURITY.md), not in public
issues.
