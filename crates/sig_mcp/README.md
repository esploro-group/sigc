# sig_mcp

The [Model Context Protocol](https://modelcontextprotocol.io) server behind
`sigc mcp`. Built on the official Rust SDK, [`rmcp`](https://crates.io/crates/rmcp),
with a stdio transport.

Tools (all read-only): `check_strategy`, `run_backtest`, `explain_operator`,
`language_reference`, `list_examples`, `get_example`.

The operator table, language reference, sample prices and strategy library are
embedded from copies in `assets/`. Refresh them with
`scripts/sync-mcp-assets.sh`; the `assets_match_repo` test fails if they drift.

```bash
cargo test -p sig_mcp
python3 scripts/mcp_smoke.py   # end-to-end over real stdio
```

See <https://docs.esploro.group/sigc/integrations/mcp/>.
