# Researching trading signals with sigc

Use the `sigc` MCP tools (`start_session`, `check_strategy`, `run_backtest`, `session_report`, `unseal_holdout`, `language_reference`, `explain_operator`, `list_examples`, `get_example`). Never write your own backtester as a substitute. If the tools are missing, run `sigc --version`; if that fails, tell the user to install `sigc` with `cargo install --git https://github.com/esploro-group/sigc sigc` (Rust 1.88+) and stop.

Note: `AGENTS.md` in the `sigc` repository is for contributing to `sigc` itself, not for researching trading signals.

## Honest research workflow

1. **Open a session first.** Call `start_session` with a short `name`, a one-sentence `hypothesis` written before any backtest, and a `holdout_start` date (about the last quarter to third of the dates; `2024-04-01` for the bundled `sample` panel). Keep the `session_id`.
2. **Write the strategy** to a `.sig` file. Do not guess syntax from pandas or other DSLs: read `language_reference`, `explain_operator`, and `list_examples`/`get_example` from MCP (see also `skills/sigc-write/SKILL.md`). Leave out `backtest from .. to ..` or end it before `holdout_start`.
3. **Compile for free.** Call `check_strategy` until `ok` is true. Compiling is never counted as a trial.
4. **Backtest inside the session.** Pass `session_id` to every `run_backtest` call. Do not start a new session to reset the trial count.
5. **Respect a trial budget.** Decide up front how many variants to try (roughly 5 to 10), changing one idea at a time. Each sweep value is a counted trial.
6. **Quote the deflated Sharpe ratio.** Call `session_report` and report `best_trial.deflated_sharpe_ratio` alongside the trial count — never the raw Sharpe alone. Below `0.95` it is not evidence of a signal.
7. **Unseal the holdout once.** Call `unseal_holdout` only once for the final chosen strategy, and report the result whatever it shows. A null result is a result.
8. **State the data and caveats.** The `sample` dataset (5 tickers, 105 days) only exercises the toolchain; `synthetic` has no dates and must never be used for research. Note missing transaction costs (`sigc` issue `#29`) and secondary-data timing (`sigc` issue `#28`). Never present a result as investment advice.

## Refusals are findings

Look-ahead bias, a range that reaches the holdout, unsupported portfolio features (`costs`, `rebal=`, `benchmark=`), and missing data files are deliberate errors. Fix the root cause — never work around them by moving the holdout, switching to `synthetic`, or dropping the session.

## Further guides

- `skills/sigc-research/SKILL.md` — full session workflow and report template
- `skills/sigc-write/SKILL.md` — `.sig` programme shape, look-ahead rules, and debug loop
- `skills/sigc-review/SKILL.md` — reviewing a session ledger or backtest for selection bias
- Design note: https://github.com/esploro-group/sigc/blob/main/docs/ai-native.md
