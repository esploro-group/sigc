Explain the `sigc` research session `{session_id}` in plain language without overstating the result.

1. Call `session_report` with `session_id: "{session_id}"`.
2. State the recorded `hypothesis`, `trials`, `distinct_strategies`, `ledger_chain`, and `ledger_head`.
3. Report the best trial's raw Sharpe alongside `best_trial.deflated_sharpe_ratio` and `best_trial.probabilistic_sharpe_ratio` (if deflated DSR < `0.95`, state clearly that it is not evidence of a signal; if `trials == 1` or Sharpe variance is `0`, note that nothing was deflated).
4. Report `holdout_state` and, if unsealed, the `holdout_result` plainly — even if it is much lower than in-sample or negative.
5. State dataset caveats (`sample` and `synthetic` only exercise the toolchain; note no transaction costs — `sigc` issue `#29` — and secondary-data timing — `sigc` issue `#28`). Give a concise verdict and never present results as investment advice.
