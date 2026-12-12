# DuckDB and Parquet

sigc reads CSV and Parquet price panels in **wide** form: a `date` column plus
one numeric column per asset. Most warehouses store prices **long**
(`date, symbol, close`). DuckDB converts between the two in one query and can
read sigc's JSON reports back.

## Long table to sigc panel

```sql
-- bars(date DATE, symbol VARCHAR, close DOUBLE), from Parquet, Postgres, S3 ...
COPY (
    SELECT strftime(date, '%Y-%m-%d') AS date, * EXCLUDE (date)
    FROM (PIVOT bars ON symbol USING first(close) GROUP BY date)
    ORDER BY date
) TO 'panel.parquet' (FORMAT parquet);
```

```sig
data:
  prices: load parquet from "panel.parquet"
```

Write `date` as ISO text (`YYYY-MM-DD`), as above; that is what the backtester's
date filter expects.

## Report back into DuckDB

```bash
sigc run momentum.sig --output report.json
```

```sql
SELECT metrics.sharpe_ratio, metrics.max_drawdown, rigor.probabilistic_sharpe_ratio
FROM read_json_auto('report.json');
```

`--output report.csv` writes a two-column `metric,value` file instead.

## Runnable example

[`examples/duckdb/duckdb_pipeline.py`](https://github.com/esploro-group/sigc/tree/main/examples/duckdb)
does the whole round trip on the bundled sample data:

```bash
uv run examples/duckdb/duckdb_pipeline.py
```

!!! note "Column order"
    PIVOT orders asset columns alphabetically. On the bundled sample this
    gives a different result from the original CSV column order, because the
    backtester breaks ranking ties (for example during the look-back warm-up,
    when every signal is empty) by column position. Keep column order fixed
    between runs you compare.
