---
description: Research a trading-signal idea in a sigc research session (sealed holdout, counted trials, deflated Sharpe)
argument-hint: <idea, e.g. "5-day losers outperform on the sample data">
---

Research this trading-signal idea with sigc: $ARGUMENTS

Follow the sigc-research skill from start to finish: open a session with a hypothesis and a holdout before any backtest, write and check the strategy with the sigc-write skill, run every backtest with the session id, read `session_report`, unseal the holdout once for the final strategy, and report with the skill's template. If no idea was given, ask for one before starting a session.
