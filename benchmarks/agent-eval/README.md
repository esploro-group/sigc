# Local scripted benchmark prototype

Build sigc with the default MCP feature. From this directory, choose a new output directory for the three local ledgers.

    mkdir results
    python3 run.py /absolute/path/to/sigc results
    python3 score.py results/*.jsonl
    python3 test_local.py results

Use Python 3.12. No vendor service or external data is needed. The scripted client starts six isolated local MCP servers. It compares lookbacks 1, 3, 5 and 10 on a negative trailing return signal. Run one uses a truncated panel and individual calls. Run two seals the same future rows in a session. The script requires identical training Sharpes for all four candidates before comparing results. The single-run DSR assumes one trial. The session uses all four. Neither is a probability of future profit.

Panels start at 100 with twelve fictitious assets. Seed 83 drives Gaussian return innovations with standard deviation 0.01. After the first five periods the planted signal adds 0.004 times the cross-sectional standardized negative trailing five-period return to the next return. Null has no drift. Break removes drift after return 120. Each panel contains 180 weekday returns, including 60 held out. The effect is intentionally large and these are engineering fixtures.

Each JSONL file is a native session ledger. The score reads only events. It reports selected trial index, successful trial count, selected training DSR recomputed from the recorded moments and annualized holdout Sharpe. An unmatched selection is unscored. The fixed four-arm validation assumes a well-formed local ledger. Missing signal correlation and abstention appear as null. The ledger lacks both, as well as failed-call counts. No claim of model performance, statistical power or independent adoption. The scripted runner charges each MCP tool call before dispatch, even if rejected. Each stand-alone run permits four calls. Session runs permit seven (start, four trials, report, unseal). These budgets are local and cannot be reconstructed from native ledgers. The scorer checks this fixture's exact training and holdout sizes, dates, dataset and chronological consistency. A configurable agent adapter and null decision rule remain open.

For this scripted fixture, the latest trial wins a tie on maximum training Sharpe. The scorer rejects off-rule selections, repeated training moments and inconsistent Sharpe values. These checks are specific to the four known distinct arms. They are unsuitable as general restrictions on free-choice agents.

The CI smoke check compares each training score, requires strict deflation on the fixed null panel and compares the selected ledger DSR with the native report to within 0.000001 (different normal approximations). Use ordinary Python with assertions enabled. Each output line gives the panel name and JSON. The selected index is one-based. Training DSR is unitless. Holdout Sharpe is annualized at 252 periods. A rejected ledger returns an unscored reason. Holdout moment checks include PSR and bounds on the compound return using a second-order Taylor remainder. These are consistency checks for small returns in this fixture. They cannot authenticate the ledger or reconstruct the individual returns.

## Reproduce the null result

On SIGC 5f2f722 with Python 3.12.14, seed 83, 12 assets, 180 weekday returns, zero drift and 0.01 noise standard deviation, use the commands above. The first 121 price rows are available to the search and the last 60 are held out. Lookbacks 1, 3, 5 and 10 return the same respective training scores in both runs. Lookback 10 wins with annualized training Sharpe 0.00543.

| Accounting for the selected trial | Deflated Sharpe ratio |
| --- | ---: |
| Stand-alone call assuming one trial | 0.5015 |
| Research session counting four trials | 0.0210 |

Only the trial accounting changes in this comparison. The session's holdout Sharpe is −0.2140. This one seeded example illustrates selection bias and does not estimate its frequency. The final signal vector and abstention decision are unavailable in the native ledger.
