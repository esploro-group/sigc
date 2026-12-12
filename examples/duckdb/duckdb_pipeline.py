# /// script
# requires-python = ">=3.9"
# dependencies = ["duckdb>=1.1"]
# ///
"""DuckDB -> Parquet -> sigc -> DuckDB.

Most price stores are long (date, symbol, close). sigc reads a wide panel
(one `date` column plus one column per asset). This script:

1. builds a long table in DuckDB (here from the bundled sample CSV; swap in
   your own query against Parquet files, Postgres, S3, ...),
2. PIVOTs it to the wide panel and writes Parquet,
3. runs `sigc run momentum.sig --output report.json`,
4. reads the JSON report back into DuckDB for further analysis.

    uv run examples/duckdb/duckdb_pipeline.py
    SIGC=target/debug/sigc uv run examples/duckdb/duckdb_pipeline.py
"""

import os
import shutil
import subprocess
import sys
import tempfile

import duckdb

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
SAMPLE = os.path.join(REPO, "docs", "examples", "data", "sample_prices.csv")
SIGC = os.environ.get("SIGC", "sigc")


def main() -> int:
    work = tempfile.mkdtemp(prefix="sigc-duckdb-")
    con = duckdb.connect()

    # 1. A long (date, symbol, close) table, the usual warehouse shape.
    con.execute(f"""
        CREATE TABLE bars AS
        UNPIVOT (SELECT * FROM read_csv_auto('{SAMPLE}'))
        ON COLUMNS(* EXCLUDE (date)) INTO NAME symbol VALUE close
    """)
    n, syms = con.execute("SELECT count(*), count(DISTINCT symbol) FROM bars").fetchone()
    print(f"long table: {n} rows, {syms} symbols")

    # 2. Wide panel for sigc: date as ISO text, one float column per symbol.
    panel = os.path.join(work, "panel.parquet")
    con.execute(f"""
        COPY (
            SELECT strftime(date, '%Y-%m-%d') AS date, * EXCLUDE (date)
            FROM (PIVOT bars ON symbol USING first(close) GROUP BY date)
            ORDER BY date
        ) TO '{panel}' (FORMAT parquet)
    """)
    print("wrote", panel)

    # 3. Backtest with the sigc CLI.
    shutil.copy(os.path.join(HERE, "momentum.sig"), work)
    report = os.path.join(work, "report.json")
    run = subprocess.run(
        [SIGC, "run", "momentum.sig", "--output", "report.json"],
        cwd=work, capture_output=True, text=True,
    )
    if run.returncode != 0:
        print(run.stdout, run.stderr, file=sys.stderr)
        return 1

    # 4. Query the report with DuckDB.
    row = con.execute(f"""
        SELECT metrics.sharpe_ratio, metrics.max_drawdown, metrics.turnover,
               rigor.probabilistic_sharpe_ratio
        FROM read_json_auto('{report}')
    """).fetchone()
    print("sharpe={:.2f} max_drawdown={:.2%} turnover={:.2f} psr={:.2f}".format(*row))
    print("dataset: docs/examples/data/sample_prices.csv (illustrative sample, 5 tickers)")
    shutil.rmtree(work)
    return 0


if __name__ == "__main__":
    sys.exit(main())
