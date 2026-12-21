//! Regenerate with scripts/gen_kernel_golden.py. CI needs only the CSV.
use polars::prelude::{NamedFrom, Series};
use sig_runtime::kernels::*;

#[test]
fn kernels_match_reference() {
    const WINDOW: usize = 5;
    let mut lines = include_str!("fixtures/kernels_golden.csv").lines();
    let header: Vec<_> = lines.next().unwrap().split(',').collect();
    let rows: Vec<_> = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect();
    assert_eq!(rows.len(), 60);
    assert_eq!(header[0], "input");
    let values: Vec<Option<f64>> = rows
        .iter()
        .map(|row| {
            assert_eq!(row.len(), header.len());
            (!row[0].is_empty()).then(|| row[0].parse().unwrap())
        })
        .collect();
    let x = Series::new("input".into(), values);
    assert_eq!(x.null_count(), 1);
    let results = [
        ("rolling_mean", rolling_mean(&x, WINDOW)),
        ("rolling_std", rolling_std(&x, WINDOW)),
        ("rolling_sum", rolling_sum(&x, WINDOW)),
        ("rolling_min", rolling_min(&x, WINDOW)),
        ("rolling_max", rolling_max(&x, WINDOW)),
        ("ema", ema(&x, WINDOW)),
        ("decay_linear", decay_linear(&x, WINDOW)),
        ("rsi", rsi(&x, WINDOW)),
        ("ts_zscore", ts_zscore(&x, WINDOW)),
        ("ts_rank", ts_rank(&x, WINDOW)),
        ("ts_skew", ts_skew(&x, WINDOW)),
        ("ts_kurt", ts_kurt(&x, WINDOW)),
        ("cumsum", cumsum(&x)),
        ("cumprod", cumprod(&x)),
        ("cummax", cummax(&x)),
        ("cummin", cummin(&x)),
    ];
    assert_eq!(header.len(), results.len() + 1);
    for (index, (name, result)) in results.into_iter().enumerate() {
        let column = index + 1;
        assert_eq!(header[column], name);
        let series = result.unwrap();
        let actual = series.f64().unwrap();
        assert_eq!(actual.len(), rows.len(), "{name}");
        for (i, row) in rows.iter().enumerate() {
            let expected: f64 = row[column].parse().unwrap();
            let value = actual
                .get(i)
                .unwrap_or_else(|| panic!("{name} null at index {i}"));
            assert!(
                (value - expected).abs() <= 1e-9,
                "{name} at index {i}: expected {expected}, got {value}"
            );
        }
    }
}
