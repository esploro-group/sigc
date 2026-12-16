# sig_mcp

The [Model Context Protocol](https://modelcontextprotocol.io) server behind
`sigc mcp`. Built on the official Rust SDK, [`rmcp`](https://crates.io/crates/rmcp),
with a stdio transport.

Tools: `check_strategy`, `run_backtest`, `explain_operator`,
`language_reference`, `list_examples`, `get_example`, and the research-session
tools `start_session`, `session_report` and `unseal_holdout` (`src/session.rs`).
Only the session tools, and `run_backtest` with a `session_id`, write anything:
an append-only JSON Lines ledger per session under `--ledger-dir`
(default `$SIGC_LEDGER_DIR`, then `<root>/.sigc/ledger`).

The operator table, language reference, sample prices and strategy library are
embedded from copies in `assets/`. Refresh them with
`scripts/sync-mcp-assets.sh`; the `assets_match_repo` test fails if they drift.

```bash
cargo test -p sig_mcp
python3 scripts/mcp_smoke.py   # end-to-end over real stdio
```

See <https://docs.esploro.group/sigc/integrations/mcp/>.
