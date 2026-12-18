---
name: sigc-write
description: Write, fix and debug sigc strategy files (.sig) - the data, params, signal and portfolio blocks, operator arguments, and sigc's look-ahead (peek) rules. Use when creating or editing a .sig file, when check_strategy or `sigc compile` reports an error, or when a strategy is refused for look-ahead bias.
---

# Write and debug a .sig strategy

## Learn the language from sigc, not from memory

sigc's language is small and specific. Do not guess syntax from pandas or other DSLs; read the embedded references:

- `language_reference`: the whole language as Markdown. Read it once before your first strategy.
- `explain_operator` with a `name` (one operator's signature and example), or with no arguments (every operator by category).
- `list_examples` and `get_example`: 23 working strategies by style. Start from the closest one.

If a name fails with `Unknown function`, check it with `explain_operator`: the operator table is authoritative (for example, the n-period difference is `delta`). Without the MCP tools, the same material is in the sigc repository: `docs/language-reference.md`, `docs/reference/operators-table.md` and `strategies/`.

## Shape of a program

```text
data:
  prices: load csv from "data/prices.csv"

params:
  lookback = 10

signal momentum:
  r = ret(prices, lookback)
  emit winsor(zscore(r), p=0.05)

portfolio main:
  weights = rank(momentum).long_short(top=0.2, bottom=0.2)
```

- The price file is wide: a `date` column (`YYYY-MM-DD`) and one column per asset.
- Operator settings bind by position, then keyword (`ret(prices, 10)` equals `ret(prices, periods=10)`), and must be constants: numbers, `params:` names, or arithmetic on them. An unknown keyword such as `period=` is an error.
- At most one `portfolio`. `weights` must be `<signal>.long_short(top, bottom)`. Costs, `rebal=` and `benchmark=` are not supported yet and are compile errors; do not add them.
- `backtest from A to B` is optional. Inside a research session with a holdout, omit it (or end it before the holdout).
- A `macro` binds its arguments like an operator: by position, then keyword, with defaults for the rest. `number` arguments must be constants. Its `let` names stay inside it, and it must end with `emit`.

## Look-ahead rules

Every value carries a `peek`: how many bars into the future it reads. An emitted signal with `peek > 0` does not compile.

- A negative period reads the future: `ret(x, -1)`, `lag(x, -5)`, `delta(x, -1)`. There is no legitimate use in a signal.
- Weights set on date t earn the next bar's return, so a signal built from data up to t is already tradeable. Do not shift it forward "to be safe" with a negative lag, and do not add a target or forward return to the signal.
- Cross-sectional operators (`rank`, `zscore`, `winsor`, `demean`, ...) use only the current date's assets. Time-series operators use only past and current bars.
- If the compiler reports look-ahead bias, find the operator with a negative period (the message names the signal and how many bars it reads) and remove the forward reference. Never work around the check.

## Debug loop

1. Write the file in the project, for example `strategies/<idea>.sig`.
2. Call `check_strategy` with `path`. It is free and is not a trial. Read `diagnostics` (message, line, column) and fix one error at a time.
3. When `ok` is true, check that `parameters` and `data_sources` are what you meant.
4. Only then backtest, inside a research session (the `sigc-research` skill).

With a shell instead of MCP: `sigc compile file.sig` (exit code 1 on error) and `sigc explain file.sig` (the compiled graph with every resolved setting).
