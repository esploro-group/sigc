# Coding agents (Claude Code, Codex, Cursor, Gemini)

Install sigc once, connect it to your coding agent, then ask the agent to research a signal. The
agent writes a `.sig` strategy, checks it, backtests it inside a research session with a sealed
holdout, and reports the deflated Sharpe ratio with the number of trials. You do not have to
explain any of that to it: the plugin's skills and the MCP server's instructions do.

## What you get

| Harness | What you get | Setup |
|---|---|---|
| Claude Code | MCP server, three skills, `/sigc:research` and `/sigc:doctor` | [Plugin](#claude-code) |
| OpenAI Codex CLI | MCP server and the same skills | [Plugin or `config.toml`](#codex) |
| Cursor | MCP server | [`.cursor/mcp.json`](#cursor) |
| Gemini CLI, Antigravity CLI | MCP server, research rules, and three skills | [Extension / plugin](#gemini-cli) |
| VS Code agent mode | MCP server | [`.vscode/mcp.json`](#other-mcp-clients-vs-code-agent-mode) |

Harnesses without skills get the same workflow from the MCP server's instructions; you can also
paste the [project snippet](#a-snippet-for-your-projects-agentsmd) into your project.

## Install sigc

The plugin and the MCP configurations below run the `sigc` on your `PATH`; they do not download a
binary. sigc is not published to crates.io or any package registry, and there are no release
binaries yet ([#6](https://github.com/esploro-group/sigc/issues/6)), so build it from GitHub:

```bash
cargo install --git https://github.com/esploro-group/sigc sigc
sigc --version
```

This needs Rust 1.88 or later, a C compiler and CMake, and on Linux `pkg-config` and the OpenSSL
headers. It takes a few minutes and puts `sigc` in `~/.cargo/bin`. The MCP server is part of the
default build (`sigc mcp`).

If `sigc` is missing, the plugin's MCP server stops with a message that says how to install it,
and `/sigc:doctor` (Claude Code) tells you the same. If `sigc` is installed somewhere that is not
on the agent's `PATH`, set `SIGC_BIN` to its full path.

## Claude Code

From your shell:

```bash
claude plugin marketplace add esploro-group/sigc
claude plugin install sigc@sigc
```

or inside a session:

```text
/plugin marketplace add esploro-group/sigc
/plugin install sigc@sigc
```

The marketplace is the sigc repository itself (`.claude-plugin/marketplace.json`); nothing is
fetched from anywhere else. Start a new session in your project, then run `/sigc:doctor` to check
the setup.

The plugin provides:

| Component | Name | Use |
|---|---|---|
| MCP server | `sigc` | `sigc mcp --root <your project>`; session ledgers go to `<your project>/.sigc/ledger` |
| Skill | `sigc-research` | Research a signal honestly: session, holdout, budget, deflated Sharpe, report template |
| Skill | `sigc-write` | Write and debug `.sig` files, and the look-ahead rules |
| Skill | `sigc-review` | Review a backtest or session result for selection bias, data and holdout problems |
| Command | `/sigc:research <idea>` | Run the research skill on an idea |
| Command | `/sigc:doctor` | Check that `sigc` and its MCP tools work, without creating any trials |

Claude loads the skills when a request matches them, so "research whether 5-day losers outperform"
is enough. Relative paths in tool calls resolve against your project directory.

To try a local checkout of the plugin without installing it: `claude --plugin-dir /path/to/sigc`.
To add only the MCP server, without skills: `claude mcp add sigc -- sigc mcp`.

## Codex

### Plugin (MCP server and skills)

Codex reads the same marketplace file:

```bash
codex plugin marketplace add esploro-group/sigc
codex plugin add sigc@sigc
```

This installs the `sigc` MCP server and the `sigc-research`, `sigc-write` and `sigc-review`
skills (listed as `sigc:sigc-research` and so on). Pick one from `/skills` or by typing `$`, or just
describe the task and let Codex choose it. Codex starts the server in the directory you run Codex from, so relative `.sig` and data
paths resolve there.

### MCP server only

```bash
codex mcp add sigc -- sigc mcp
```

or add this to `~/.codex/config.toml` (or `.codex/config.toml` in a trusted project):

```toml
[mcp_servers.sigc]
command = "sigc"
args = ["mcp"]
# Relative .sig and data paths resolve against the directory Codex starts the
# server in. To pin it, uncomment:
# args = ["mcp", "--root", "/path/to/your/project"]
startup_timeout_sec = 20
# Backtests on large panels can take longer than the 60 s default.
tool_timeout_sec = 300
```

To add the skills without the plugin, copy them into your user skills folder:

```bash
git clone --depth 1 https://github.com/esploro-group/sigc /tmp/sigc-src
mkdir -p ~/.agents/skills && cp -R /tmp/sigc-src/skills/sigc-* ~/.agents/skills/
```

### AGENTS.md is for contributors

The `AGENTS.md` at the root of the sigc repository tells agents how to build and test sigc
itself. It is not a guide to using sigc for research. For that, use the skills above, or paste
the snippet below into your own project's `AGENTS.md`.

### A snippet for your project's AGENTS.md

For harnesses that do not load the sigc skills, this gives an agent the rules. It is the short
form of the `sigc-research` skill.

```markdown
## Researching trading signals with sigc

Use the sigc MCP tools. Never write your own backtester.

1. Before any backtest, call `start_session` with a one-line `hypothesis` and a `holdout_start`
   date (about the last quarter of the data; `2024-04-01` for the bundled sample). Pass its
   `session_id` to every `run_backtest`. Do not start a new session to reset the count.
2. Write strategies to `.sig` files. Learn the syntax from `language_reference`,
   `explain_operator` and `get_example`. Call `check_strategy` until it compiles; that is free.
   Omit the `backtest from .. to ..` line so the holdout is excluded automatically.
3. Decide a budget of about 5 to 10 variants before you start; each backtest is a counted trial.
4. Quote `session_report`'s deflated Sharpe ratio with the trial count, not the best raw Sharpe.
   Below 0.95 it is not evidence.
5. Call `unseal_holdout` once, for the final strategy, and report the result whatever it is.
6. Say what the data was. The `sample` dataset only exercises the toolchain. Treat refusals
   (look-ahead bias, holdout overlap, unsupported features) as findings: fix the cause.
```

## Cursor

`.cursor/mcp.json` in your project (or `~/.cursor/mcp.json` for every project):

```json
{
  "mcpServers": {
    "sigc": {
      "type": "stdio",
      "command": "sigc",
      "args": ["mcp", "--root", "${workspaceFolder}"]
    }
  }
}
```

Cursor has no sigc rules file yet; add the [project snippet](#a-snippet-for-your-projects-agentsmd)
to your project's rules or `AGENTS.md`.

## Gemini CLI

### Extension (MCP server and research rules)

Install the extension directly from GitHub (`gemini-extension.json`, `GEMINI.md` and `skills/`):

```bash
gemini extensions install https://github.com/esploro-group/sigc
```

This starts `sigc mcp` from the `sigc` on your `PATH` (or `SIGC_BIN`) and loads `GEMINI.md`, a
short set of honest-research rules derived from `skills/sigc-research/SKILL.md`.

### Antigravity plugin (MCP server, skills and suggested prompts)

Google has replaced Gemini CLI with Antigravity CLI for most accounts. Install the native
Antigravity plugin (`plugin.json`, `mcp_config.json` and `skills/`):

```bash
agy plugin install https://github.com/esploro-group/sigc
```

If you already installed the Gemini CLI extension, you can also migrate it with
`agy plugin import gemini`. Validate a local checkout with `agy plugin validate . --strict`.

### MCP server only

Gemini CLI (user scope; omit `-s user` to add it to the project's `.gemini/settings.json`):

```bash
gemini mcp add -s user sigc sigc mcp
```

or in `~/.gemini/settings.json`:

```json
{
  "mcpServers": {
    "sigc": {
      "command": "sigc",
      "args": ["mcp"],
      "timeout": 300000
    }
  }
}
```

In Antigravity, MCP servers live in `~/.gemini/config/mcp_config.json` (or
`.agents/mcp_config.json` in a workspace), with the same `mcpServers` shape, and
`agy mcp add sigc sigc mcp` adds it from the shell. See the
[Antigravity MCP docs](https://antigravity.google/docs/mcp/).

## Worked example

A research session on the bundled sample, as an agent runs it through the MCP tools. The project
holds `prices.csv` (a copy of `docs/examples/data/sample_prices.csv`) and two strategies,
`strategies/reversal_5.sig` and `strategies/reversal_10.sig`, which differ only in `lookback`:

```text
data:
  prices: load csv from "prices.csv"

params:
  lookback = 5

signal reversal:
  r = ret(prices, lookback)
  emit winsor(zscore(-r), p=0.05)

portfolio main:
  weights = rank(reversal).long_short(top=0.2, bottom=0.2)
```

The numbers below are from sigc 0.1.0; the session ids and timestamps will differ on your machine.

**User:** Research whether short-term losers outperform on the sample data.

**Agent** opens a session before running anything:

```text
start_session {"name": "short-term reversal",
               "hypothesis": "Stocks with the lowest 5-day return outperform over the next day",
               "holdout_start": "2024-04-01"}
-> {"session_id": "s1797453358-dfcf3f5b", "holdout": {"start": "2024-04-01"}}
```

writes `strategies/reversal_5.sig`, checks it (free), and backtests it in the session:

```text
check_strategy {"path": "strategies/reversal_5.sig"}
-> {"ok": true, "diagnostics": [], "parameters": [{"name": "lookback", "default": 5.0}]}

run_backtest {"path": "strategies/reversal_5.sig", "session_id": "s1797453358-dfcf3f5b",
              "dataset": "declared"}
-> periods 61, sharpe_ratio -3.43, deflated_sharpe_ratio 0.04,
   session: trial 1, holdout_rows_excluded 44
```

tries one variant, which is trial 2:

```text
run_backtest {"path": "strategies/reversal_10.sig", "session_id": "s1797453358-dfcf3f5b",
              "dataset": "declared"}
-> sharpe_ratio -2.45, rigor: trials 2, deflated_sharpe_ratio 0.09
```

reads the session, then unseals the holdout once for the strategy it set out to test:

```text
session_report {"session_id": "s1797453358-dfcf3f5b"}
-> trials 2, distinct_strategies 2, best_trial: #2 (lookback 10), sharpe_ratio -2.45,
   probabilistic_sharpe_ratio 0.12, deflated_sharpe_ratio 0.09, holdout_state "sealed"

unseal_holdout {"session_id": "s1797453358-dfcf3f5b", "path": "strategies/reversal_5.sig",
                "dataset": "declared"}
-> trials_before_unseal 2, matches_trial 1, holdout 2024-04-01 to 2024-05-31 (44 periods):
   total_return -0.022, sharpe_ratio -0.95
```

and reports:

```text
Hypothesis:  Stocks with the lowest 5-day return outperform over the next day
Data:        prices.csv, the bundled sample: 5 tickers, 2024-01-02 to 2024-05-31;
             holdout from 2024-04-01 (44 rows), research on the 61 rows before it
Session:     s1797453358-dfcf3f5b, ledger .sigc/ledger/s1797453358-dfcf3f5b.jsonl
Trials:      2 backtests, 2 distinct strategies
Best trial:  #2 reversal_10.sig: Sharpe -2.45 (raw, best of 2)
Deflated:    DSR 0.09 (PSR 0.12), deflated by 2 trials
Holdout:     reversal_5.sig (trial 1), unsealed once: Sharpe -0.95, return -2.2%
Verdict:     No evidence of a reversal effect: every research trial lost money and the
             holdout did too.
Caveats:     5 assets and 105 days only exercise the toolchain; no transaction costs (#29).
```

A further `run_backtest` in this session is refused (`its holdout was unsealed, so further trials
would no longer be honest research`), so the count cannot be quietly extended.

## Troubleshooting

| Symptom | Fix |
|---|---|
| The `sigc` MCP server shows as failed | Run `sigc --version` in a new shell. If it is missing, install it (see [Install sigc](#install-sigc)). GUI apps may not see your shell's `PATH`: set `SIGC_BIN` (plugin) or use the absolute path from `which sigc` as `command`. |
| `path` arguments are not found | Relative paths resolve against `--root`, which is your project directory for the plugin and the directory the harness starts the server in otherwise. Pass `--root` or use absolute paths. |
| `refused: the strategy's backtest range ... reaches into the sealed holdout` | Remove the `backtest from .. to ..` line, or end it before `holdout_start`. Refused runs are not counted. |
| A backtest times out | Raise the harness's tool timeout (`tool_timeout_sec` in Codex, `timeout` in Gemini CLI). |
| Where are the ledgers? | `<root>/.sigc/ledger/<session_id>.jsonl`, or `$SIGC_LEDGER_DIR`. Commit them with the strategy they produced. |

## Other MCP clients: VS Code agent mode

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

## What is next

The agent-facing roadmap is in [the AI-native design](https://github.com/esploro-group/sigc/blob/main/docs/ai-native.md#roadmap).
Items that change what an agent can do from these harnesses:
`sigc session` from the CLI ([#77](https://github.com/esploro-group/sigc/issues/77)),
`--json` on every command ([#80](https://github.com/esploro-group/sigc/issues/80),
[#86](https://github.com/esploro-group/sigc/issues/86)),
MCP resources and prompts ([#81](https://github.com/esploro-group/sigc/issues/81),
[#82](https://github.com/esploro-group/sigc/issues/82)),
`list_sessions` ([#87](https://github.com/esploro-group/sigc/issues/87)) and
a full session example in Python ([#88](https://github.com/esploro-group/sigc/issues/88)).
Harness support itself: a Gemini CLI / Antigravity extension ([#93](https://github.com/esploro-group/sigc/issues/93)),
Cursor rules ([#94](https://github.com/esploro-group/sigc/issues/94)), an eval of skill triggering
([#95](https://github.com/esploro-group/sigc/issues/95)), Codex-native skill metadata
([#96](https://github.com/esploro-group/sigc/issues/96)) and a lighter plugin install
([#97](https://github.com/esploro-group/sigc/issues/97)).
Issues with the [`ai-native`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aai-native)
label are open to contributors.
