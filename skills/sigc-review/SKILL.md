---
name: sigc-review
description: Review a sigc backtest or research result for selection bias, look-ahead, data and reporting problems. Use when asked whether a sigc backtest, session report, Sharpe ratio or strategy claim is credible, or before presenting your own sigc results.
---

# Review a sigc backtest result

A backtest number means little without knowing how many others were tried, on what data, and whether the test data was seen. Check these in order, and say which checks you could not do.

## 1. Was the search counted?

- Is there a `session_id`? Call `session_report` with it and read the counts yourself rather than trusting a summary. The ledger is `<ledger-dir>/<session_id>.jsonl` (default `.sigc/ledger/` in the project); each line is a `session_started`, `trial` or `holdout_unsealed` event. The ledger is hash-chained: a report that loads means no line was edited, inserted or removed, except possibly at the end. If the agent quoted a `ledger_head`, check it matches the report's; `ledger_chain: "unchained"` means edits cannot be detected.
- No session means the number is one draw from an unknown search. Treat its `deflated_sharpe_ratio` as optimistic: outside a session it uses only the `trials` and `trial_sharpe_variance` the caller passed (default 1 and 0, which deflate nothing).
- Several session ledgers for the same idea suggest the count was reset. Add their trials together.
- Compare `trials` with `distinct_strategies`. Many trials of near-identical strategies overstate the burden a little (sigc assumes independent trials); that is the safe direction.

## 2. Is the headline the deflated number?

- The claim should quote `best_trial.deflated_sharpe_ratio` with the trial count, not the raw `sharpe_ratio`. Below 0.95 it is not evidence of a signal.
- With one trial, or zero Sharpe variance, the DSR equals the PSR: nothing was deflated. Say so.
- Check `periods`. A few dozen bars give a wide confidence interval whatever the Sharpe; compare with `rigor.min_track_record_length` from `run_backtest`.

## 3. Was the holdout respected?

- `session_report` shows `holdout_state` and `holdout_result`. A result is out-of-sample only if it came from `unseal_holdout`, once, for a strategy chosen before unsealing.
- `matches_trial` in the `holdout_unsealed` event says which research trial used the same source. A final strategy that matches no trial was changed after the research runs; ask why.
- A holdout Sharpe much lower than the in-sample one is the expected sign of selection, not bad luck. Report it plainly.

## 4. What was the data?

- Read `dataset` and `provenance` on each result. `sample` (5 tickers, 105 days) and `synthetic` (random walk) only exercise the toolchain; no market claim can rest on them.
- For `declared` data, note the file, assets, first and last date, and `provenance.data.blake3`. Fewer than about 20 assets makes the long/short book a handful of names.
- Secondary `data:` sources are used as of their `date` column with no separate availability date (sigc issue #28): fundamentals dated by period end can leak. Check what the file's dates mean.

## 5. What does the backtest leave out?

- No transaction costs: every portfolio rebalances every bar at zero cost (sigc issue #29). Check `metrics.turnover`; high turnover with a small edge will not survive costs.
- Weights set on date t earn the next bar's return; look-ahead in the signal is a compile error, so a strategy that compiled does not read future bars of its inputs. It can still use a data file that was itself built with hindsight (survivorship, restated values).

## Write the review

Give a verdict in one sentence (credible / weak / not evidence), then the findings in the order above, each with the field you read. Suggest the cheapest next step, such as rerunning the search inside a session with a holdout. Never describe a result as investment advice.
