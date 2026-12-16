---
name: sigc-research
description: Research a trading signal, alpha or factor honestly with sigc. Use when the user asks to find, test, research, compare or evaluate a quantitative trading signal or strategy, or to backtest an idea in sigc. Runs every backtest inside a sigc research session with a sealed holdout, and reports the deflated Sharpe ratio with the trial count.
---

# Research a signal honestly with sigc

An agent with a backtester is a fast strategy search, and the best of many backtests looks good even when nothing works. sigc counts your backtests for you. Your job is to let it: open a session before you look at any result, run every backtest inside it, and report what the session says.

## Before you start

- You need the sigc MCP tools (`start_session`, `check_strategy`, `run_backtest`, `session_report`, `unseal_holdout`, and so on). If they are missing, run `sigc --version`. If that fails, tell the user to install sigc with `cargo install --git https://github.com/esploro-group/sigc sigc` and stop. Do not write your own backtester as a substitute.
- Choose the data. `dataset: "sample"` is the bundled panel: 5 tickers, 105 trading days, 2024-01-02 to 2024-05-31. It exercises the toolchain and says nothing about markets. `dataset: "declared"` uses the first file in the strategy's `data:` block, resolved against the project root. `synthetic` has no dates, so it cannot hold a holdout; never use it for research.
- Choose a holdout before you see any result: roughly the last quarter to third of the dates. For `sample` use `2024-04-01`.

## Workflow

1. **Open a session.** Call `start_session` with a short `name`, a one-sentence `hypothesis` written before any backtest (what you expect and why), and `holdout_start`. Keep the `session_id`.
2. **Write the strategy** to a `.sig` file in the project. Follow the `sigc-write` skill. Leave out the `backtest from .. to ..` line, or end it before the holdout; a range that reaches the holdout is refused.
3. **Compile for free.** Call `check_strategy` until `ok` is true. Compiling is never counted.
4. **Backtest inside the session.** Call `run_backtest` with `path`, `session_id` and the dataset. Every result is a counted trial. Never call `run_backtest` without the `session_id` during research, and never start a second session to reset the count.
5. **Iterate with a budget.** Decide up front how many variants you will try (about 5 to 10), and change one idea at a time, for a stated reason. A sweep over lookbacks is a sweep: each value is a trial.
6. **Read the session.** Call `session_report`. Its `best_trial.deflated_sharpe_ratio` is deflated by the session's own trial count and Sharpe variance. Below 0.95 it is not evidence of a signal.
7. **Unseal once, at the end.** When you have chosen the one strategy you would put forward, call `unseal_holdout` with the session id and that strategy's path. It works once per session, and the session takes no more backtests afterwards. If the user wants to keep iterating, do not unseal; say the holdout is still sealed.
8. **Report** using the template below, whatever the numbers show. A null result is a result.

## Refusals are findings

Look-ahead bias, a range that reaches the holdout, an unsupported portfolio feature (costs, `rebal=`, `benchmark=`) and a missing data file are errors on purpose. Fix the cause. Do not work around them by moving the holdout, switching to `synthetic`, or dropping the session.

## Report template

```text
Hypothesis:   <as recorded in start_session>
Data:         <dataset kind, file, assets, first and last date>; holdout from <date>
Session:      <session_id>, ledger <path>
Trials:       <trials> backtests, <distinct_strategies> distinct strategies
Best trial:   #<n> <file>: Sharpe <x> (raw, selected from <trials>; not evidence on its own)
Deflated:     DSR <y> (PSR <z>), deflated by <trials> trials
Holdout:      <holdout Sharpe and return from unseal_holdout>, or "still sealed"
Verdict:      <one or two plain sentences: is there evidence, and how strong>
Caveats:      <short sample, no transaction costs (sigc issue #29), sample data, ...>
```

Never quote the best raw Sharpe ratio without the trial count and the deflated figure next to it, and never present a result as investment advice.

## More

- The design behind sessions, the ledger, deflation and the holdout: https://github.com/esploro-group/sigc/blob/main/docs/ai-native.md
- Reviewing a result someone else produced: the `sigc-review` skill.
