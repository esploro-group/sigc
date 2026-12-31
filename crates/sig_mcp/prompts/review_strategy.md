Review the `sigc` strategy at `{path}` for correctness and honest research hygiene.

1. Call `check_strategy` with `path: "{path}"` and inspect any diagnostics, `parameters`, and `data_sources`.
2. Check for look-ahead bias (negative periods in `lag`/`ret`/`delta`, emitted signals with `peek > 0`) and confirm secondary `data:` sources are not treated as point-in-time safe (`sigc` issue `#28`).
3. Check for unsupported portfolio features (`costs`, `rebal=`, `benchmark=` — `sigc` issue `#29`) and note if turnover is likely to erase small edges once costs are modelled.
4. Check whether `params:` values look overly tuned, and remind the reader to evaluate inside a `sigc` research session (`start_session` → `run_backtest(session_id)` → `session_report` → single `unseal_holdout`) rather than trusting a single uncounted run.
5. Give a plain-language verdict (credible / weak / not evidence) backed by exact tool outputs. Never present results as investment advice.
