Research the trading signal idea "{idea}" honestly using the `sigc` MCP tools.

- Dataset: `{dataset}`
- Holdout start date: `{holdout_start}`

Follow this workflow strictly:
1. Call `start_session` with a short `name`, a one-sentence `hypothesis` written before any backtest, and `holdout_start: "{holdout_start}"`. Record the `session_id`.
2. Learn exact syntax from `language_reference`, `explain_operator`, and `list_examples` / `get_example`. Write the strategy to a `.sig` file without a `backtest from .. to ..` range that reaches `{holdout_start}`.
3. Call `check_strategy` until `ok` is true. Compiling is free and is not counted as a trial.
4. Decide a small variant budget up front (roughly 5 to 10 variants) and pass `session_id` to every `run_backtest` call with `dataset: "{dataset}"`. Never start a second session to reset the trial count.
5. Call `session_report` and quote `best_trial.deflated_sharpe_ratio` with the trial count and `ledger_head` — never quote a raw Sharpe ratio on its own. Below `0.95` it is not evidence of a signal.
6. Treat refusals (look-ahead bias, holdout overlap, unsupported portfolio features, missing data files) as findings to fix at the root cause.
7. Call `unseal_holdout` only once, for the final chosen strategy, and report the result whatever it shows. Note caveats (short sample, no transaction costs — `sigc` issue `#29`, secondary-data timing — `sigc` issue `#28`). Never present results as investment advice.
