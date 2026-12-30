<p align="center">
  <a href="https://sigc.esploro.group"><img src="docs/assets/sigc-hero.svg" alt="sigc: the quant's compiler" width="820"></a>
</p>

<p align="center">
  <b>The Quant's Compiler: from alpha idea to production in minutes.</b><br>
  A typed signal language and Rust runtime for cross-sectional strategies. The compiler rejects signals that read future bars, and each backtest reports how much of its Sharpe ratio survives multiple testing.
</p>

<p align="center">
  <b>Pre-release.</b> No binaries or packages yet, and some of the language is not implemented. See <a href="#status">Status</a>.
</p>

<p align="center">
  <a href="https://github.com/esploro-group/sigc/actions/workflows/ci.yml"><img src="https://github.com/esploro-group/sigc/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://crates.io/crates/sigc"><img src="https://img.shields.io/crates/v/sigc.svg" alt="crates.io"></a>
  <a href="https://docs.esploro.group/sigc/"><img src="https://img.shields.io/badge/docs-docs.esploro.group-14324f" alt="Documentation"></a>
  <a href="documentation/docs/integrations/mcp.md"><img src="https://img.shields.io/badge/MCP-server-b79b52" alt="MCP server"></a>
  <a href="#licence"><img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue" alt="Licence: MIT OR Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://sigc.esploro.group">Website</a> ·
  <a href="https://docs.esploro.group/sigc/">Documentation</a> ·
  <a href="#quickstart">Quickstart</a> ·
  <a href="#mcp-server-for-ai-assistants">MCP server</a> ·
  <a href="#integrations">Integrations</a>
</p>

---

## Why sigc

Most signal research lives in notebooks, where a misaligned index or a `shift(-1)` can leak the future into a backtest without anyone noticing. sigc moves that work into a small language with a compiler:

- **Look-ahead bias is a compile error.** Every operator carries how far it peeks forward in time. If an emitted signal reads a bar that would not be observable at decision time, compilation fails with the signal's name and the number of bars it leaks. The runtime keeps the same promise: time-series operators read only past bars, cross-sectional operators read only the current date's cross-section, and a test checks that changing later data never changes an earlier signal.
- **Backtests come with a statistical health check.** Each `sigc run` reports the probabilistic Sharpe ratio, a deflated Sharpe ratio for multiple testing, a Bonferroni haircut, a sign-flip permutation p-value and a minimum track record length.
- **One binary from research to service.** `sigc compile`, `sigc run`, `sigc daemon`, an LSP server for editors and an MCP server for AI assistants all share the same compiler and runtime.

<p align="center">
  <img src="docs/assets/screenshots/cli-lookahead-error.png" alt="sigc compile examples/leaky/future_return.sig fails with a look-ahead bias type error" width="760">
</p>

## Status

sigc is pre-release. The compiler, the look-ahead check, the backtester, the CLI, the MCP server, the language server and the rigor statistics work and are tested. The backtester evaluates signals on a dates x assets panel: cross-sectional operators work across the assets of each date, results do not depend on the column order of the data files, and every `data:` source is loaded and used as of each date. The rules are in the [backtesting docs](documentation/docs/backtesting/index.md#how-a-backtest-is-computed). What is not there yet:

- The `portfolio` block supports `<signal>.long_short(top, bottom)` rebalanced every bar, with no transaction costs. Costs, rebalancing schedules and benchmarks are compile errors until they are implemented ([#29](https://github.com/esploro-group/sigc/issues/29)).
- Secondary data sources are aligned by their `date` column; there is no separate availability date for fundamentals yet ([#28](https://github.com/esploro-group/sigc/issues/28)).
- The bundled sample data (5 tickers, 105 days) exercises the toolchain; a backtest on it says nothing about a strategy.
- There are no releases yet. Build from source as below. `install.sh` does not work until there is a release ([#6](https://github.com/esploro-group/sigc/issues/6)), and `sigc` 0.1.0 on crates.io is older than this repository ([#7](https://github.com/esploro-group/sigc/issues/7)).

How the fixes change existing results is being discussed in the [design RFC](https://github.com/esploro-group/sigc/discussions/16). Help is welcome: see [Contributing](#contributing).

## Quickstart

There are no prebuilt binaries yet, so you build sigc from source. You need:

- Rust 1.88 or newer ([rustup.rs](https://rustup.rs)).
- A C compiler and CMake (the daemon's `nng` dependency builds a C library).
- On Linux, `pkg-config` and the OpenSSL headers. On Debian or Ubuntu: `sudo apt install build-essential cmake pkg-config libssl-dev`. On Fedora: `sudo dnf install gcc cmake pkgconf openssl-devel`. On macOS: `xcode-select --install` and `brew install cmake`.

Then clone, build and run the quickstart strategy on the bundled sample data:

```bash
git clone https://github.com/esploro-group/sigc
cd sigc
cargo install --locked --path crates/sigc   # builds and installs the `sigc` binary into ~/.cargo/bin
sigc run examples/quickstart.sig
```

The first build compiles about 570 crates and takes 10 to 30 minutes depending on the machine; `--locked` uses the dependency versions CI tests. `sigc run` prints a results section and a statistical rigor section. The sample file is `docs/examples/data/sample_prices.csv`: 5 tickers, 105 daily rows from 2024-01-02 to 2024-05-31. It is there to show the tool working end to end. A Sharpe ratio measured on 105 rows of 5 tickers is not evidence of anything; bring a longer, wider panel to judge a strategy.

Other things to try:

```bash
sigc compile examples/leaky/future_return.sig     # rejected: look-ahead bias
sigc explain examples/quickstart.sig              # print the compiled node graph
sigc run examples/quickstart.sig -o report.json   # write the report as JSON (or .csv)
sigc run examples/quickstart.sig --synthetic      # try a strategy on a labelled synthetic panel
sigc --help
```

> `cargo install sigc` installs 0.1.0 from crates.io, which predates the MCP server and the fixes in this repository. Until the next release, build from a clone as above, or install straight from Git:
> `cargo install --locked --git https://github.com/esploro-group/sigc sigc`

## A strategy

```
// examples/quickstart.sig
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```

A program declares its data, defines signals as expressions over price panels, and builds a portfolio from them. `sigc explain` shows what this compiles to:

```
Node Graph:
  #1: Ret { periods: 10 } [#0] -> Float64
  #2: Zscore [#1] -> Float64
  #3: Winsor { lower: 0.05, upper: 0.95 } [#2] -> Float64
```

> The `portfolio` block decides what is backtested: the signal it names, the `long_short` fractions and the `backtest from ... to ...` range (the whole data file when there is no range). See [Status](#status) for what is not supported yet.

The [strategy library](strategies/) has 23 example strategies across momentum, mean reversion, volatility, statistical arbitrage, technical and multi-factor styles. The [operator reference](https://docs.esploro.group/sigc/operators/) documents 67 operators.

## Features

| | What it does |
|---|---|
| Typed DSL | `data`, `params`, `signal` and `portfolio` blocks; shapes and dtypes are checked at compile time |
| Point-in-time safety | Every node tracks its forward peek, and emitted signals with peek > 0 fail to compile; at run time, no signal depends on data after its date |
| Operators | Time series (`ret`, `lag`, `delta`, rolling stats), cross-sectional (`rank`, `zscore`, `winsor`, `demean`), technical indicators and more; see the [operator table](https://docs.esploro.group/sigc/operators/) |
| Backtester | Long/short portfolios over a wide price panel, reporting total and annualised return, Sharpe, Sortino, Calmar, max drawdown and turnover |
| Statistical rigor | PSR, DSR (`--trials N` and `--trial-sharpe-variance V`, the variance of the trials' per-period Sharpe ratios; without `V` the CLI reports n/a), Bonferroni haircut, permutation p-value, minimum track record length |
| Data | CSV and Parquet locally; S3 and HTTP sources; `sigc fetch` pulls a daily panel into Parquet |
| Caching | Content-addressed cache of compiled IR (`sigc cache stats`, `verify`, `clear`) |
| Service mode | `sigc daemon` plus `sigc request ping/compile/run/status/shutdown` over TCP |
| Editor support | `sigc-lsp` provides diagnostics, hover and completion; there is a VS Code extension in [`editors/vscode`](editors/vscode) |
| MCP server | `sigc mcp` lets Claude, Cursor, VS Code and other MCP clients check, explain and backtest strategies |
| Python | `pysigc` (PyO3) exposes compile, backtest and the rigor functions to Python and Jupyter |

## Use it from Claude Code or Codex

Install sigc, add the plugin, and ask your agent to research a signal. The plugin's skills make the agent open a research session with a sealed holdout, count every backtest, and report the deflated Sharpe ratio with the trial count.

```bash
cargo install --git https://github.com/esploro-group/sigc sigc   # Rust 1.88+; no registry releases

# Claude Code
claude plugin marketplace add esploro-group/sigc
claude plugin install sigc@sigc

# OpenAI Codex CLI
codex plugin marketplace add esploro-group/sigc
codex plugin add sigc@sigc
```

Then: *"Research whether 5-day losers outperform on the sample data."* Setup for Cursor, Gemini CLI and VS Code, the `~/.codex/config.toml` block, and a worked session are in [Coding agents](documentation/docs/integrations/agent-harnesses.md).

## MCP server for AI assistants

`sigc mcp` runs a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio. An assistant can then write a strategy, compile it, read the diagnostics, fix the strategy and backtest it, all without shell access. Research sessions count every backtest the assistant runs and keep a holdout sealed until the end (see [For AI agents](#for-ai-agents)). The only files the server writes are session ledgers.

| Tool | Purpose |
|---|---|
| `check_strategy` | Compile a strategy (inline source or a `.sig` path) and return structured diagnostics with line and column |
| `run_backtest` | Compile and backtest on the bundled sample, a synthetic panel or the strategy's own data. Returns the metrics, the rigor section and a description of the dataset |
| `explain_operator` | Signature and description of an operator, with suggestions for misspelt names |
| `language_reference` | The language reference, so the model writes valid syntax |
| `list_examples` / `get_example` | Browse and fetch the strategy library |
| `start_session` / `session_report` / `unseal_holdout` | Open a research session with a trial ledger and an optional sealed holdout; report the trial count and the deflated Sharpe ratio; test the final strategy on the holdout, once |
| `list_sessions` | List the sessions in the ledger, newest first, with trial counts and holdout state |

Claude Code:

```bash
claude mcp add sigc -- sigc mcp
```

Claude Desktop (`claude_desktop_config.json`), Cursor (`.cursor/mcp.json`) and other clients that use `mcpServers`:

```json
{
  "mcpServers": {
    "sigc": { "command": "sigc", "args": ["mcp"] }
  }
}
```

VS Code (`.vscode/mcp.json`):

```json
{
  "servers": {
    "sigc": { "type": "stdio", "command": "sigc", "args": ["mcp"] }
  }
}
```

Relative `.sig` paths resolve against the working directory, or against `--root <dir>` if given. Registry metadata is in [`mcp/server.json`](mcp/server.json) and full setup notes are in the [MCP guide](documentation/docs/integrations/mcp.md).

<p align="center">
  <img src="docs/assets/screenshots/mcp-python-client.png" alt="examples/agents/mcp_client.py listing the sigc MCP tools, checking a strategy and backtesting it on the bundled sample" width="760">
</p>

## For AI agents

If you are an agent using sigc to research a strategy, these are the rules. [`llms.txt`](llms.txt) has the same rules and links to the reference material; [docs/ai-native.md](docs/ai-native.md) explains the design.

1. **Open a session before you search.** Call `start_session` with a one-line `hypothesis` and, when the data allows, a `holdout_start` date. Pass the returned `session_id` to every `run_backtest`. Each run is then recorded in the session's ledger with its parameters, a hash of the strategy and a fingerprint of the data, and counted.
2. **Iterate on the research data only.** Rows from `holdout_start` on are cut from every backtest in the session. A strategy whose `backtest from .. to ..` range reaches the holdout is refused: end the range before it, or leave the range out. `check_strategy` is free; only backtests count.
3. **Quote the deflated number.** `session_report` gives the trial count, the variance of the trials' Sharpe ratios and the best trial's deflated Sharpe ratio. Quote that, with the trial count, the session id and `ledger_head` (a hash that commits to every trial in the ledger), instead of the best raw Sharpe ratio. Below 0.95 it is not evidence of a signal.
4. **Unseal once, at the end.** `unseal_holdout` scores one final strategy on the holdout. It can be called once per session, and the session is closed afterwards. Report the holdout result whatever it shows.
5. **Say what the data was.** Every result carries a `dataset` and a `provenance` block. The bundled `sample` (5 tickers, 105 days) only exercises the toolchain, and `synthetic` is a random walk; results on either say nothing about markets.
6. **Treat refusals as findings.** Look-ahead bias, unsupported portfolio features, missing data and holdout overlaps are errors on purpose. Fix the cause; do not work around it.

A session, from an MCP client:

```text
start_session {"name": "reversal", "hypothesis": "5-day losers outperform", "holdout_start": "2024-04-01"}
run_backtest  {"path": "my_reversal.sig", "session_id": "s1797...-1a2b3c4d"}     # trial 1, 2, ...
session_report {"session_id": "s1797...-1a2b3c4d"}
unseal_holdout {"session_id": "s1797...-1a2b3c4d", "path": "my_reversal.sig"}   # once
```

Ledgers are JSON Lines files under `sigc mcp --ledger-dir <dir>` (default `$SIGC_LEDGER_DIR`, then `<root>/.sigc/ledger`). Keep them with the strategy: they are the record of how it was found.

## Integrations

| Integration | Example | How it is tested |
|---|---|---|
| **MCP** (Claude Code, Claude Desktop, Cursor, VS Code) | [`mcp/`](mcp/), [MCP guide](documentation/docs/integrations/mcp.md) | `crates/sig_mcp/tests`, `scripts/mcp_smoke.py` |
| **Python MCP client** | [`examples/agents/mcp_client.py`](examples/agents/mcp_client.py) (`uv run examples/agents/mcp_client.py`) | Run by hand; output in the screenshot above |
| **Research session over MCP** | [`examples/agents/research_session.py`](examples/agents/research_session.py): compare three lookbacks on the bundled sample, then evaluate the selected trial on a sealed holdout | `uv run examples/agents/research_session.py` |
| **Claude Agent SDK** | [`examples/agents/claude_agent.py`](examples/agents/claude_agent.py): an agent that writes, checks and backtests a strategy through the MCP server | Needs credentials and makes billed calls, so it is not run in CI |
| **Python (pysigc)** | [`crates/pysigc`](crates/pysigc): Python 3.9 to 3.12, then `pip install maturin && maturin develop -m crates/pysigc/Cargo.toml` | `crates/pysigc/tests` (pytest, CI) |
| **Jupyter** | [`examples/notebooks/pysigc_quickstart.ipynb`](examples/notebooks/pysigc_quickstart.ipynb): a lookback sweep with the DSR deflated across the sweep, committed with its outputs | Executed before commit |
| **DuckDB / Parquet** | [`examples/duckdb/duckdb_pipeline.py`](examples/duckdb/duckdb_pipeline.py): long table to wide Parquet, run sigc, then query the JSON report in DuckDB | Run by hand |
| **VS Code / LSP** | [`editors/vscode`](editors/vscode), `sigc-lsp` binary | `crates/sig_lsp` tests |
| **Docker** | [`Dockerfile`](Dockerfile), [`docker-compose.yml`](docker-compose.yml) | Not built in CI. The release workflow builds and pushes the image on version tags |
| **Prometheus** | `sig_runtime::metrics()` renders counters and timings in Prometheus text format (`export_prometheus`); [`deploy/prometheus.yml`](deploy/prometheus.yml) is a scrape config | The daemon does not serve `/metrics` yet, so you need to expose it yourself |

<p align="center">
  <img src="docs/assets/screenshots/lsp-diagnostics-hover.png" alt="Editor view rendered from real sigc-lsp responses: a look-ahead diagnostic and hover documentation for zscore" width="760">
</p>

**VS Code extension.** The extension is not on the Marketplace yet. CI builds the `.vsix` on every push (download the `sigc-vscode` artifact from a [CI run](https://github.com/esploro-group/sigc/actions/workflows/ci.yml)), or build it yourself with `cd editors/vscode && npm ci && npm run package`, then `code --install-extension sigc-0.1.0.vsix` and set `sigc.server.path` to your `sigc-lsp`. Build the language server with `cargo install --locked --path crates/sig_lsp`; any editor with a generic LSP client can run `sigc-lsp` over stdio. The screenshot above is rendered from the real `sigc-lsp` diagnostics and hover responses for [`scripts/screenshots/leaky_demo.sig`](scripts/screenshots/leaky_demo.sig).

**Container images.** No image has been published yet. From the next tagged release, the release workflow pushes to `ghcr.io/esploro-group/sigc`. Older docs referred to `ghcr.io/skelf-Research/sigc`, which never had an image. For now, build locally with `docker build -t sigc .`. See [Docker deployment](documentation/docs/production/docker.md).

**Used by [shadowdesk](https://github.com/esploro-group/shadowdesk).** shadowdesk runs the real sigc compiler (through `pysigc` or `sigc compile`) on every `.sig` signal before a strategy may use it, refuses a signal that fails the look-ahead check, and records the result and the file's SHA-256 with each decision. sigc does not expose its per-date signal panel yet, so shadowdesk computes signal values with its own reference evaluator for now.

## Architecture

```mermaid
flowchart LR
  src[".sig source"] --> parser["sig_compiler<br/>parse, type and peek check"]
  parser --> ir["IR graph<br/>(sig_types)"]
  ir --> cache[("sig_cache<br/>content-addressed")]
  ir --> rt["sig_runtime<br/>operators, backtest, rigor"]
  data[("CSV / Parquet / S3 / HTTP")] --> rt
  rt --> report["report<br/>terminal, JSON, CSV"]

  cli["sigc CLI<br/>compile, run, explain, daemon"] --> parser
  lsp["sigc-lsp"] --> parser
  mcp["sigc mcp<br/>(sig_mcp)"] --> parser
  mcp --> rt
  py["pysigc<br/>(Python)"] --> parser
  py --> rt
```

| Crate | Role |
|---|---|
| [`sig_types`](crates/sig_types) | AST, IR and shared types |
| [`sig_compiler`](crates/sig_compiler) | Parser, type checker and look-ahead analysis; lowers to IR |
| [`sig_runtime`](crates/sig_runtime) | Operator kernels, data loaders, backtester, rigor statistics |
| [`sig_cache`](crates/sig_cache) | Content-addressed artifact cache |
| [`sigc`](crates/sigc) | Command-line interface and daemon |
| [`sig_lsp`](crates/sig_lsp) | Language server (`sigc-lsp`) |
| [`sig_mcp`](crates/sig_mcp) | MCP server (`sigc mcp`) |
| [`pysigc`](crates/pysigc) | Python bindings |

## Documentation

- [Documentation site](https://docs.esploro.group/sigc/): [getting started](https://docs.esploro.group/sigc/getting-started/quickstart/), [quant guide](https://docs.esploro.group/sigc/quant-guide/), [strategies](https://docs.esploro.group/sigc/strategies/), [operators](https://docs.esploro.group/sigc/operators/), [Python](https://docs.esploro.group/sigc/integrations/python/)
- The source lives in [`documentation/`](documentation/). Build it with `mkdocs build -f documentation/mkdocs.yml`.

<p align="center">
  <img src="docs/assets/screenshots/docs-mcp-page.png" alt="The MCP server page of the sigc documentation site" width="760">
</p>

Some documentation pages describe planned features. Where a docs page and the code disagree, the code and this README describe what ships.

## Roadmap

Planned work is grouped into milestones, and every item is an issue on the [roadmap board](https://github.com/orgs/esploro-group/projects/1):

- [0.2: results you can trust](https://github.com/esploro-group/sigc/milestone/1): the backtester computes what the language says ([#1](https://github.com/esploro-group/sigc/issues/1) to [#5](https://github.com/esploro-group/sigc/issues/5), [#26](https://github.com/esploro-group/sigc/issues/26)), reports record what produced them ([#27](https://github.com/esploro-group/sigc/issues/27)), and the first release ships ([#6](https://github.com/esploro-group/sigc/issues/6) to [#8](https://github.com/esploro-group/sigc/issues/8)).
- [0.3: a research workflow](https://github.com/esploro-group/sigc/milestone/2): point-in-time fundamentals and sector neutralisation ([#28](https://github.com/esploro-group/sigc/issues/28)), transaction costs ([#29](https://github.com/esploro-group/sigc/issues/29)), sweeps and walk-forward with honest trial counts ([#30](https://github.com/esploro-group/sigc/issues/30)), signal diagnostics ([#31](https://github.com/esploro-group/sigc/issues/31)), DataFrames in Python ([#32](https://github.com/esploro-group/sigc/issues/32)) and a formatter ([#33](https://github.com/esploro-group/sigc/issues/33)).
- [Later: point-in-time universes and scale](https://github.com/esploro-group/sigc/milestone/3): survivorship-free universes ([#34](https://github.com/esploro-group/sigc/issues/34)) and a performance budget at realistic scale ([#35](https://github.com/esploro-group/sigc/issues/35)).

The [AI-native roadmap](docs/ai-native.md) ([`ai-native`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aai-native) issues) makes sigc the place where an agent does quant research honestly: session ledgers from the CLI, effective trial counts and PBO across a session, JSON output for every command, MCP resources and prompts, reproducible provenance, and a benchmark of whether agents find planted signals without overfitting.

Items labelled [`roadmap`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aroadmap) are larger pieces of work that one person can own end to end; each lists the design questions to settle first. [docs/ROADMAP.md](docs/ROADMAP.md) has the same plan in more detail.

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the checks CI runs: `cargo fmt`, clippy, `cargo test --workspace --exclude pysigc`, the pysigc tests and `scripts/smoke.sh`. Please also read the [Code of Conduct](CODE_OF_CONDUCT.md). Open work is on the [roadmap board](https://github.com/orgs/esploro-group/projects/1); comment on an issue to claim it. [AGENTS.md](AGENTS.md) lists the build, test and lint commands. Ask questions in [Discussions](https://github.com/esploro-group/sigc/discussions/categories/q-a).

**Security.** Please report vulnerabilities privately to hello@esploro.group rather than opening a public issue. See [SECURITY.md](SECURITY.md).

sigc is research software. Backtest results describe the past on the data you supply. They are not investment advice.

## Further reading

[*Governed by Design*](https://github.com/esploro-group/governed-by-design) is an open book series from Esploro Group Press on building compliant AI agents in financial services. These chapters discuss the problems this project addresses:

- *Governance & Risk*, Chapter 4: [Model Risk Management (SS1/23)](https://esploro-group.github.io/governed-by-design/governance/gov-4/)

The book's [tools page](https://esploro-group.github.io/governed-by-design/tools/) lists this project next to open-source alternatives.

<!-- contributors:start -->
## Contributors

Thank you to everyone who has contributed:

<a href="https://github.com/WTFitsmemyself" title="WTFitsmemyself"><img src="https://github.com/WTFitsmemyself.png?size=96" width="48" height="48" alt="WTFitsmemyself"></a> <a href="https://github.com/mario4tier" title="mario4tier"><img src="https://github.com/mario4tier.png?size=96" width="48" height="48" alt="mario4tier"></a> <a href="https://github.com/guestgituser67" title="guestgituser67"><img src="https://github.com/guestgituser67.png?size=96" width="48" height="48" alt="guestgituser67"></a> <a href="https://github.com/sunny-chokshi" title="sunny-chokshi"><img src="https://github.com/sunny-chokshi.png?size=96" width="48" height="48" alt="sunny-chokshi"></a> <a href="https://github.com/easedai" title="easedai"><img src="https://github.com/easedai.png?size=96" width="48" height="48" alt="easedai"></a> <a href="https://github.com/hunkyukang" title="hunkyukang"><img src="https://github.com/hunkyukang.png?size=96" width="48" height="48" alt="hunkyukang"></a> <a href="https://github.com/suirindo" title="suirindo"><img src="https://github.com/suirindo.png?size=96" width="48" height="48" alt="suirindo"></a><a href="https://github.com/vidde7" title="vidde7"><img src="https://github.com/vidde7.png?size=96" width="48" height="48" alt="vidde7"></a><a href="https://github.com/jay23606" title="jay23606"><img src="https://github.com/jay23606.png?size=96" width="48" height="48" alt="jay23606"></a><a href="https://github.com/DYNOSuprovo" title="DYNOSuprovo"><img src="https://github.com/DYNOSuprovo.png?size=96" width="48" height="48" alt="DYNOSuprovo"></a><a href="https://github.com/shivasync0" title="shivasync0"><img src="https://github.com/shivasync0.png?size=96" width="48" height="48" alt="shivasync0"></a><a href="https://github.com/ADAMAMZAR" title="ADAMAMZAR"><img src="https://github.com/ADAMAMZAR.png?size=96" width="48" height="48" alt="ADAMAMZAR"></a><a href="https://github.com/yashnimde-ship-it" title="yashnimde-ship-it"><img src="https://github.com/yashnimde-ship-it.png?size=96" width="48" height="48" alt="yashnimde-ship-it"></a><a href="https://github.com/PiyushNile1509" title="PiyushNile1509"><img src="https://github.com/PiyushNile1509.png?size=96" width="48" height="48" alt="PiyushNile1509"></a><a href="https://github.com/chronostrophe" title="chronostrophe"><img src="https://github.com/chronostrophe.png?size=96" width="48" height="48" alt="chronostrophe"></a><a href="https://github.com/JoseFernandoMunguiaZertuche" title="JoseFernandoMunguiaZertuche"><img src="https://github.com/JoseFernandoMunguiaZertuche.png?size=96" width="48" height="48" alt="JoseFernandoMunguiaZertuche"></a>

Want to join them? Pick a [good first issue](https://github.com/esploro-group/sigc/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22+no%3Aassignee), comment to claim it, and see [CONTRIBUTING.md](CONTRIBUTING.md).
Your merged work also counts toward **[Esploro talent](https://github.com/esploro-group/talent)**, the hub where organisations find and hire people who have shipped esploro-group projects.
<!-- contributors:end -->

## Licence

Dual-licensed under either of

- MIT licence ([LICENSE-MIT](LICENSE-MIT))
- Apache Licence, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 licence, is dual-licensed as above, without any additional terms or conditions.

## Part of Esploro

`sigc` is built by **[Esploro](https://www.esploro.group)**, which does evidence-first investment research and open-sources the tools it builds to do it.

[Website](https://sigc.esploro.group) · [Documentation](https://docs.esploro.group/sigc)

| Project | Description |
| --- | --- |
| [closegate](https://github.com/esploro-group/closegate) | The policy chokepoint for finance AI agents: policy-as-code, human-in-the-loop approval, audit log. |
| [bondfoundry](https://bondfoundry.esploro.group) | An AI assistant for the buy-side fixed-income desk, and a reference implementation of the FINOS AI Governance Framework v2.0. |
| eventindex | Event-risk hedging for treasury and risk teams: express timing, regulatory and macro exposures, with audit trails. (Not yet public.) |
| autoxgb | AutoML for financial tabular data built around XGBoost: walk-forward validation, SHAP explanations and model cards. (Not yet public.) |

<sub>© Skelf Research Limited. Released under MIT OR Apache-2.0.</sub>
