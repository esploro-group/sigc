//! Operator settings bind by position, by keyword and through `params:`
//! names (#1). Before the fix only literal keyword arguments were read:
//! `ret(prices, lookback)` and `ret(prices, 10)` silently used `periods=1`.

use sig_types::Operator;

fn compile(params: &str, body: &str) -> Result<sig_types::Ir, String> {
    let source = format!(
        "data:\n  prices: load csv from \"x.csv\"\n\nparams:\n  lookback = 10\n{params}\nsignal s:\n{body}\n"
    );
    sig_compiler::Compiler::new()
        .compile(&source)
        .map_err(|e| e.to_string())
}

fn ops(params: &str, body: &str) -> Vec<Operator> {
    compile(params, body)
        .unwrap_or_else(|e| panic!("{body:?} failed to compile: {e}"))
        .nodes
        .into_iter()
        .map(|n| n.operator)
        .collect()
}

fn err(params: &str, body: &str) -> String {
    match compile(params, body) {
        Ok(_) => panic!("{body:?} should not compile"),
        Err(e) => e,
    }
}

#[test]
fn ret_binds_every_form_to_the_same_period() {
    for call in [
        "ret(prices, 10)",
        "ret(prices, periods=10)",
        "ret(prices, lookback)",
        "ret(prices, periods=lookback)",
        "ret(prices, lookback * 2 - 10)",
    ] {
        let ops = ops("", &format!("  emit {call}"));
        assert!(
            ops.contains(&Operator::Ret { periods: 10 }),
            "{call} lowered to {ops:?}"
        );
    }
}

#[test]
fn windowed_operators_bind_positional_and_params_values() {
    let cases: Vec<(&str, Operator)> = vec![
        ("lag(prices, lookback)", Operator::Lag { periods: 10 }),
        ("delta(prices, 3)", Operator::Delta { periods: 3 }),
        (
            "rolling_mean(prices, lookback)",
            Operator::RollingMean { window: 10 },
        ),
        ("rolling_std(prices, 5)", Operator::RollingStd { window: 5 }),
        (
            "rolling_sum(prices, window=lookback)",
            Operator::RollingSum { window: 10 },
        ),
        ("rolling_min(prices, 7)", Operator::RollingMin { window: 7 }),
        ("rolling_max(prices, 7)", Operator::RollingMax { window: 7 }),
        (
            "ts_zscore(prices, lookback)",
            Operator::TsZscore { window: 10 },
        ),
        (
            "decay_linear(prices, 4)",
            Operator::DecayLinear { window: 4 },
        ),
        ("ema(prices, lookback)", Operator::Ema { span: 10 }),
        ("rsi(prices, 9)", Operator::Rsi { window: 9 }),
        (
            "macd(prices, fast, 30, signal=sig)",
            Operator::Macd {
                fast: 8,
                slow: 30,
                signal: 5,
            },
        ),
        ("atr(prices, lookback)", Operator::Atr { window: 10 }),
        ("bucket(prices, 4)", Operator::Bucket { n: 4 }),
        ("pow(prices, 3)", Operator::Pow { exponent: 3.0 }),
        (
            "clip(prices, -1, 1)",
            Operator::Clip {
                min: -1.0,
                max: 1.0,
            },
        ),
        (
            "winsor(prices, 0.05)",
            Operator::Winsor {
                lower: 0.05,
                upper: 0.95,
            },
        ),
        ("fill_nan(prices, 0)", Operator::FillNan { value: 0.0 }),
    ];
    for (call, want) in cases {
        let ops = ops("  fast = 8\n  sig = 5\n", &format!("  emit {call}"));
        assert!(
            ops.contains(&want),
            "{call} lowered to {ops:?}, want {want:?}"
        );
    }
}

#[test]
fn signal_local_constants_resolve() {
    let ops = ops("", "  n = 15\n  emit rolling_mean(prices, n)");
    assert!(
        ops.contains(&Operator::RollingMean { window: 15 }),
        "{ops:?}"
    );
}

#[test]
fn long_short_binds_positionally() {
    let ops = ops("", "  emit prices.long_short(0.3, bottom=0.1)");
    assert!(
        ops.contains(&Operator::LongShort {
            long_pct: 0.3,
            short_pct: 0.1
        }),
        "{ops:?}"
    );
}

#[test]
fn unknown_keyword_is_an_error_naming_the_accepted_ones() {
    let e = err("", "  emit ret(prices, period=10)");
    assert!(e.contains("unknown keyword 'period'"), "{e}");
    assert!(e.contains("'periods'"), "{e}");
    assert!(
        e.contains("line 8:"),
        "error should point at the argument: {e}"
    );
}

#[test]
fn too_many_arguments_is_an_error() {
    let e = err("", "  emit ret(prices, 10, 20)");
    assert!(e.contains("too many arguments to ret()"), "{e}");
    assert!(e.contains("line 8:"), "{e}");
    let e = err("", "  emit zscore(prices, 5)");
    assert!(e.contains("zscore() takes no settings"), "{e}");
}

#[test]
fn non_constant_setting_is_an_error() {
    let e = err("", "  n = ret(prices, 1)\n  emit rolling_mean(prices, n)");
    assert!(e.contains("'window' must be a constant"), "{e}");
}

#[test]
fn setting_given_twice_is_an_error() {
    let e = err("", "  emit ret(prices, 5, periods=10)");
    assert!(e.contains("'periods' is given more than once"), "{e}");
}

#[test]
fn fractional_period_is_an_error() {
    let e = err("", "  emit lag(prices, 2.5)");
    assert!(e.contains("whole number"), "{e}");
}

#[test]
fn positional_and_params_leads_are_caught_by_the_look_ahead_check() {
    let e = err("", "  emit lag(prices, -1)");
    assert!(e.contains("look-ahead"), "{e}");
    let e = err("  lead = -5\n", "  emit ret(prices, lead)");
    assert!(e.contains("look-ahead"), "{e}");
}

#[test]
fn time_series_momentum_uses_its_params() {
    let source =
        std::fs::read_to_string("../../strategies/momentum/time_series_momentum.sig").unwrap();
    let ir = sig_compiler::Compiler::new().compile(&source).unwrap();
    let ops: Vec<_> = ir.nodes.iter().map(|n| n.operator.clone()).collect();
    assert!(ops.contains(&Operator::Lag { periods: 252 }), "{ops:?}");
    assert!(ops.contains(&Operator::Lag { periods: 21 }), "{ops:?}");
}
