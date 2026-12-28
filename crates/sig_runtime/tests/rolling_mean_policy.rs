//! Policy comparison for #133. No production or golden fixture change.
use polars::prelude::*;
use sig_runtime::kernels::rolling_mean;

#[test]
fn compare_zero_and_missing_observations() {
    let prefix = [Some(1.), Some(3.), Some(-1.), Some(2.)];
    for (name, row, current, count, proposal) in [
        (
            "zero",
            [prefix.as_slice(), &[Some(0.)]].concat(),
            1.,
            5,
            Some(1.),
        ),
        (
            "gap",
            [prefix.as_slice(), &[None]].concat(),
            1.,
            4,
            Some(1.25),
        ),
        ("empty", vec![None; 5], 0., 0, None),
        (
            "warm-up",
            vec![Some(1.), None, Some(3.)],
            4. / 3.,
            2,
            Some(2.),
        ),
    ] {
        let series = Series::new("input".into(), row.clone());
        let output = rolling_mean(&series, 5).unwrap();
        let value = output.f64().unwrap().get(row.len() - 1).unwrap();
        let valid: Vec<f64> = row.into_iter().rev().take(5).flatten().collect();
        let mean = (!valid.is_empty()).then(|| valid.iter().sum::<f64>() / valid.len() as f64);
        assert!((value - current).abs() < 1e-12, "{name}");
        assert_eq!((valid.len(), mean), (count, proposal), "{name}");
    }
}

#[test]
fn nan_and_null_have_different_current_semantics() {
    for (values, expected) in [
        (vec![1., 3., -1., 2., f64::NAN], None),
        (vec![f64::NAN; 5], None),
        (vec![1., f64::NAN, 3.], Some(2.)),
    ] {
        let input = Series::new("input".into(), values);
        let out = rolling_mean(&input, 5).unwrap();
        let last = out.f64().unwrap().get(input.len() - 1).unwrap();
        match expected {
            Some(mean) => assert_eq!(last, mean),
            None => assert!(last.is_nan()),
        }
    }
}
