# MCP server (AI assistants)

`sigc mcp` runs a [Model Context Protocol](https://modelcontextprotocol.io)
server over stdio. Any MCP client (Claude Code, Claude Desktop, Cursor,
VS Code, or your own agent) can then look up sigc syntax, compile strategies
and run backtests without leaving the conversation.

The server is built into the `sigc` binary (Rust 1.88+). It has no network
listener. The only files it writes are research-session ledgers (see below).

## Tools

| Tool | Arguments | Returns |
|------|-----------|---------|
| `check_strategy` | `source` (text) or `path` (a `.sig` file) | `ok`, structured diagnostics (message, line, column), node count, parameters, declared data sources. Look-ahead bias is a compile error. |
| `run_backtest` | `source` or `path`; `dataset`: `sample` (default), `synthetic` or `declared`; `trials` and `trial_sharpe_variance` (for the deflated Sharpe) | Total/annualised return, Sharpe, max drawdown, turnover, Sortino, Calmar, win rate, plus probabilistic and deflated Sharpe and a permutation p-value. Always states which dataset was used. |
| `explain_operator` | `name` (optional), `category` (optional) | One operator's syntax, description and example, or every documented operator by category |
| `language_reference` | none | The language reference as Markdown |
| `list_examples` | `category` (optional) | The bundled strategy library |
| `get_example` | `name` | Source of one example strategy |
| `start_session` | `name`, `hypothesis`, `holdout_start`, `holdout_end` (all optional) | A `session_id`. Every `run_backtest` that passes it is recorded and counted; rows from `holdout_start` on are hidden from them |
| `list_sessions` | none | Every session in the ledger directory, newest first: id, name, hypothesis, start time, trial count and holdout state (`none`, `sealed` or `unsealed`). Ledger files that cannot be read are listed under `skipped`. A missing ledger directory gives an empty list |
| `session_report` | `session_id` | Trial count, distinct strategies, variance of the trials' Sharpe ratios, and the best trial's probabilistic and deflated Sharpe ratios, deflated by the session's own trial count. Also `ledger_chain` and `ledger_head`, the hash of the ledger's last line, to quote with the result |
| `unseal_holdout` | `session_id`, `source` or `path`, `dataset` | The final strategy's metrics on the holdout rows. Allowed once; the session is closed afterwards |

`run_backtest` also takes `session_id`. Every result carries a `provenance`
block: the sigc version, the IR format version, a blake3 hash of the strategy
source, the resolved `params`, the dataset and a blake3 fingerprint of the
data.

## Resources

The server also exposes read-only MCP resources (`resources/list`,
`resources/templates/list`, `resources/read`) so clients can list, cache, and
attach reference material or session ledgers without spending a tool call.
Session resources never modify the ledger, list only sessions stored in this
server's ledger directory, and reject invalid IDs, `..` traversal, and
absolute-path URIs.

| URI | MIME type | Content |
|-----|-----------|---------|
| `sigc://reference/language` | `text/markdown` | Same text as `language_reference` |
| `sigc://reference/operators` | `text/markdown` | Full operator table (`docs/reference/operators-table.md`) |
| `sigc://guide/agents` | `text/markdown` | Concise agent guide (`llms.txt`) |
| `sigc://examples/{category}/{name}` | `text/plain` | Same source text as `get_example` |
| `sigc://sessions/{session_id}` | `application/x-ndjson` | Read-only JSON Lines ledger for a verified session |
| `sigc://sessions/{session_id}/report` | `application/json` | Same summary report as `session_report` |

## Prompts

The server also exposes reusable MCP prompts (`prompts/list`, `prompts/get`)
whose Markdown templates live in `crates/sig_mcp/prompts/`:

| Prompt | Arguments | Purpose |
|--------|-----------|---------|
| `research_strategy` | `idea` (required), `holdout_start` (required), `dataset` (optional, default `"sample"`) | Run an honest research session: hypothesis, `start_session`, free `check_strategy`, counted `run_backtest(session_id)`, `session_report` with deflated Sharpe ratio and `ledger_head`, and a single `unseal_holdout` |
| `review_strategy` | `path` (required) | Check a `.sig` file for look-ahead bias, unsupported portfolio features (`#29`), secondary-data timing (`#28`), tuned params, and session discipline |
| `explain_result` | `session_id` (required) | Summarise `session_report` in plain language with trial count, deflation, holdout result, and dataset caveats without overstating |

**Research sessions.** A session's ledger is one JSON Lines file,
`<ledger-dir>/<session_id>.jsonl`, with one event per line
(`session_started`, `trial`, `holdout_unsealed`). It is append-only and is
the session's only state, so sessions survive restarts and can be committed
next to the strategy. The directory is `--ledger-dir`, else
`$SIGC_LEDGER_DIR`, else `<root>/.sigc/ledger`. Inside a session with a
holdout, a strategy whose `backtest from .. to ..` range reaches the holdout
is refused, and a strategy without a range runs on the rows before it. Refused
runs are not trials. The ledger is hash-chained: each line's `prev` is the
blake3 hash of the line before it, so an edited, inserted, deleted or moved
line is detected and the session refused. Lines cut from the end are caught
only by comparing with a `ledger_head` quoted earlier. Ledgers from before the
chain load as `unchained`. See [the AI-native design](https://github.com/esploro-group/sigc/blob/main/docs/ai-native.md).

**Datasets.** `sample` is the bundled illustrative file
`docs/examples/data/sample_prices.csv` (5 tickers, 105 trading days in 2024).
`synthetic` is a deterministic random walk (252 bars x 10 assets).
`declared` loads the first file in the strategy's `data:` block, resolved
against `--root`; if it is missing the tool returns an error rather than
silently substituting synthetic data. None of these are a basis for judging a
strategy; they exist to exercise the toolchain.

**Safety.** `path` arguments only read files ending in `.sig`. The server
writes only session ledgers, never places orders, and opens no network
connections, except that
`dataset: "declared"` will fetch an `s3://` or `https://` data source if the
strategy names one.

## Install

```bash
cargo install --git https://github.com/esploro-group/sigc sigc
sigc mcp --help
```

`--root <dir>` sets the directory that relative `.sig` and data paths resolve
against (default: the directory the client starts the server in). Logs go to
stderr; set `SIGC_LOG=debug` for more.

## Client configuration

For Claude Code and Codex, the [sigc plugin](agent-harnesses.md) sets up the server and adds
skills for honest research; the configurations below add the server alone.

=== "Claude Code"

    ```bash
    claude mcp add sigc -- sigc mcp
    # or pin the project root
    claude mcp add sigc -- sigc mcp --root /path/to/your/strategies
    ```

=== "Claude Desktop"

    `~/Library/Application Support/Claude/claude_desktop_config.json` (macOS) or
    `%APPDATA%\Claude\claude_desktop_config.json` (Windows):

    ```json
    {
      "mcpServers": {
        "sigc": {
          "command": "sigc",
          "args": ["mcp", "--root", "/path/to/your/strategies"]
        }
      }
    }
    ```

    Claude Desktop may not inherit your shell `PATH`; if `sigc` is not found,
    use the absolute path (`which sigc`, usually `~/.cargo/bin/sigc`).

=== "Cursor"

    `.cursor/mcp.json` in your project (or `~/.cursor/mcp.json`):

    ```json
    {
      "mcpServers": {
        "sigc": {
          "command": "sigc",
          "args": ["mcp"]
        }
      }
    }
    ```

=== "VS Code"

    `.vscode/mcp.json` in your workspace:

    ```json
    {
      "servers": {
        "sigc": {
          "type": "stdio",
          "command": "sigc",
          "args": ["mcp", "--root", "${workspaceFolder}"]
        }
      }
    }
    ```

## Use it from code

Python with the official MCP SDK, no LLM involved
([`examples/agents/mcp_client.py`](https://github.com/esploro-group/sigc/blob/main/examples/agents/mcp_client.py)):

```bash
uv run examples/agents/mcp_client.py
```

A Claude Agent SDK agent that writes, checks and backtests a strategy through
the server ([`examples/agents/claude_agent.py`](https://github.com/esploro-group/sigc/blob/main/examples/agents/claude_agent.py);
needs the `claude` CLI and credentials, and makes billed model calls):

```bash
uv run examples/agents/claude_agent.py "Write a 20-day mean-reversion signal"
```

## Testing

```bash
cargo test -p sig_mcp            # unit tests + JSON-RPC protocol tests
python3 scripts/mcp_smoke.py     # spawns `sigc mcp` and calls every tool over stdio
```

The registry manifest is
[`mcp/server.json`](https://github.com/esploro-group/sigc/blob/main/mcp/server.json)
(name `io.github.esploro-group/sigc`).
