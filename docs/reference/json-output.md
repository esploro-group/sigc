# JSON Output Reference (`--json`)

Pass the global `--json` flag to `sigc` to emit exactly one JSON document on
`stdout` with no ANSI escape codes. Tracing and logs are routed to `stderr`
with ANSI disabled.

Every document includes a versioned `"schema": "sigc.<command>/1"` field and
a boolean `"ok"` field.

Shared payload types (`DiagnosticOut`, `CheckOutput`, `DatasetInfo`,
`MetricsOut`, `RigorOut`, `DataFingerprint`, `Provenance`, and `WeightRow`)
live in `sig_runtime::json_out` and are reused by both the CLI and `sig_mcp`,
so field names cannot drift between CLI `--json` output and the MCP tools.

## Error envelope

When a command fails with `--json`, `sigc` exits non-zero and prints one JSON
document to `stdout`:

```json
{
  "schema": "sigc.<command>/1",
  "ok": false,
  "error": "human-readable error message",
  "diagnostics": []
}
```

For `compile --json`, compilation failures include the full `CheckOutput`
fields alongside `error` and `diagnostics`.

## `sigc compile --json` (`sigc.compile/1`)

Shares fields with MCP `check_strategy` (`CheckOutput`).

```json
{
  "schema": "sigc.compile/1",
  "ok": true,
  "file": "examples/quickstart.sig",
  "diagnostics": [],
  "nodes": 12,
  "outputs": 1,
  "parameters": [
    { "name": "lookback", "default": 20.0 }
  ],
  "data_sources": [
    { "name": "prices", "path": "docs/examples/data/sample_prices.csv" }
  ],
  "rendered": null
}
```

| Field | Type | Description |
|-------|------|-------------|
| `schema` | `string` | Always `"sigc.compile/1"`. |
| `ok` | `bool` | `true` when compilation succeeded. |
| `file` | `string \| null` | Path passed to `compile`. |
| `diagnostics` | `DiagnosticOut[]` | Structured `{ severity, message, line, column }` errors. |
| `nodes` | `number \| null` | Count of IR nodes (present on success). |
| `outputs` | `number \| null` | Count of IR outputs (present on success). |
| `parameters` | `ParamOut[]` | Declared `params:` entries (`{ name, default }`). |
| `data_sources` | `DataSourceOut[]` | Declared `data:` entries (`{ name, path }`). |
| `rendered` | `string \| null` | Compiler's human-readable error excerpt on failure. |
| `error` | `string` | Present only on failure (error envelope). |

## `sigc run --json` (`sigc.run/1`)

Shares field names and nested structs (`dataset`, `metrics`, `rigor`,
`provenance`, `weights`) with MCP `run_backtest` (`BacktestOutput`).

```json
{
  "schema": "sigc.run/1",
  "ok": true,
  "file": "examples/quickstart.sig",
  "dataset": {
    "kind": "declared",
    "description": "Data source 'prices' declared in the strategy",
    "path": "docs/examples/data/sample_prices.csv",
    "rows": 105,
    "assets": ["AAPL", "AMZN", "GOOG", "META", "MSFT"],
    "first_date": "2024-01-02",
    "last_date": "2024-05-31"
  },
  "periods": 105,
  "metrics": {
    "total_return": 0.0,
    "annualized_return": 0.0,
    "sharpe_ratio": 0.0,
    "max_drawdown": 0.0,
    "turnover": 0.0,
    "sortino_ratio": 0.0,
    "calmar_ratio": 0.0,
    "win_rate": 0.0
  },
  "rigor": {
    "trials": 1,
    "trial_sharpe_variance": 0.0,
    "probabilistic_sharpe_ratio": 0.0,
    "deflated_sharpe_ratio": 0.0,
    "haircut_sharpe": 0.0,
    "haircut_pct": 0.0,
    "permutation_pvalue": 0.0,
    "min_track_record_length": null
  },
  "provenance": {
    "periods_per_year": 252,
    "sigc_version": "0.1.0",
    "ir_format_version": 3,
    "strategy_hash": "...",
    "params": {},
    "dataset": "declared",
    "data": { "blake3": "...", "method": "file" },
    "start_date": "",
    "end_date": ""
  },
  "weights": [],
  "provenance_hash": "...",
  "weights_total_rows": 525,
  "weights_truncated": true,
  "note": "..."
}
```

| Field | Type | Description |
|-------|------|-------------|
| `schema` | `string` | Always `"sigc.run/1"`. |
| `ok` | `bool` | `true` on success. |
| `file` | `string \| null` | Path passed to `run`. |
| `dataset` | `DatasetInfo` | Panel kind (`declared` or `synthetic`), path, rows, assets, date span. |
| `periods` | `number` | Number of return observations in the backtest. |
| `metrics` | `MetricsOut` | Returns, Sharpe, Sortino, Calmar, max drawdown, turnover, win rate. |
| `rigor` | `RigorOut` | PSR, deflated Sharpe, Bonferroni haircut, permutation p-value, MinTRL. |
| `provenance` | `Provenance` | Version, IR format version, strategy blake3, params, data fingerprint, date range. |
| `weights` | `WeightRow[]` | Empty on stdout (use `--weights-out` for the full long-format table). |
| `provenance_hash` | `string` | Plan hash matching rows written by `--weights-out`. |
| `weights_total_rows` | `number` | Total rows in the long-format weights table. |
| `weights_truncated` | `bool` | `true` when `weights_total_rows > weights.len()`. |
| `note` | `string` | Standard backtest interpretation note. |

When `--output` or `--weights-out` is combined with `--json`, the files are
still written on disk and stdout contains only the single JSON document.

## Coming next (Part 2 of #80)

Schemas for `explain`, `diff`, `cache stats`, and `fetch` will be documented
here in the follow-up PR for #80.
