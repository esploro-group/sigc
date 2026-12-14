# sigc

The command-line interface for sigc, a typed signal language and Rust runtime for cross-sectional strategies.

**Pre-release.** The backtester does not yet compute what the language describes, so the backtest numbers it prints are not meaningful. See the [status section](https://github.com/esploro-group/sigc#status) of the repository README.

## Overview

`sigc` is a single binary with these subcommands:

- `compile`, `explain`: parse a `.sig` program, check types and look-ahead bias, print the compiled graph
- `run`: compile and backtest, with a statistical rigor section; `-o report.json` or `.csv` writes a report
- `diff`: compare two runs or two reports
- `fetch`: download a daily price panel to Parquet
- `daemon`, `request`: a long-running service over TCP
- `cache`: manage the compiled-IR cache
- `mcp`: a Model Context Protocol server for AI assistants

## Installation

There are no prebuilt binaries yet. Build from source (needs Rust 1.88+, a C compiler, CMake, and on Linux `pkg-config` and the OpenSSL headers):

```bash
git clone https://github.com/esploro-group/sigc.git
cd sigc
cargo install --locked --path crates/sigc
```

`cargo install sigc` currently installs 0.1.0 from crates.io, which is older than the repository and has no `mcp` subcommand.

## Quick start

From the repository root:

```bash
sigc compile examples/quickstart.sig
sigc compile examples/leaky/future_return.sig   # fails: look-ahead bias
sigc explain examples/quickstart.sig
sigc run examples/quickstart.sig
```

## Example

```sig
data:
  prices: load csv from "docs/examples/data/sample_prices.csv"

signal momentum:
  r = ret(prices, periods=10)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
  backtest from 2024-01-01 to 2024-12-31
```

Write window and period arguments as literal keywords (`periods=10`); positional and `params` arguments are not applied yet ([#1](https://github.com/esploro-group/sigc/issues/1)).

## Documentation

[docs.esploro.group/sigc](https://docs.esploro.group/sigc)

## Licence

Dual-licensed under MIT ([LICENSE-MIT](https://github.com/esploro-group/sigc/blob/main/LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](https://github.com/esploro-group/sigc/blob/main/LICENSE-APACHE)), at your option.
