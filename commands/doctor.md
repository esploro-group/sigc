---
description: Check that sigc and its MCP server are installed and working for this project
allowed-tools: Bash(sigc --version), Bash(command -v sigc)
---

Check the sigc setup and report each step as ok or failed, with the fix for anything that failed:

1. Run `sigc --version`. If it fails, the fix is `cargo install --git https://github.com/esploro-group/sigc sigc` (Rust 1.88+), then restart the session. Stop here if it is missing.
2. Check that the sigc MCP tools are available to you (`check_strategy`, `run_backtest`, `start_session`, `session_report`, `unseal_holdout`, `language_reference`, `explain_operator`, `list_examples`, `get_example`). If they are not, say so and suggest `/mcp` to see the server's status.
3. Call `get_example` with name `cross_sectional_momentum`, then `check_strategy` with its source. Report `ok` and the node count.
4. Call `check_strategy` with this source, which must be rejected for look-ahead bias, and quote the message:

   ```text
   data:
     px: load csv from "prices.csv"

   signal next_day:
     emit zscore(ret(px, periods=-1))
   ```

Do not run a backtest: a doctor check should not create trials or ledgers.
