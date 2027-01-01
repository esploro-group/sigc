//! Research sessions: a trial ledger, a sealed holdout and session-level
//! deflation.
//!
//! An agent (or a person) opens a session with `start_session`, optionally
//! declaring a holdout: the tail of the data from a given date. Every
//! `run_backtest` that names the session is recorded in the ledger with its
//! parameters, a hash of the strategy source and a fingerprint of the data,
//! and never sees holdout rows. `session_report` deflates the best Sharpe
//! ratio by the number of trials actually run and the variance of their
//! Sharpe ratios. `unseal_holdout` evaluates one strategy on the holdout,
//! once; after that the session is closed.
//!
//! The ledger is one JSON Lines file per session, `<dir>/<session_id>.jsonl`,
//! with one event per line (`session_started`, `trial`, `holdout_unsealed`).
//! It is append-only: the state of a session is whatever its file says, so
//! sessions survive server restarts and can be audited or committed.
//!
//! The ledger is hash-chained. Every line carries `prev`, the blake3 hash
//! (hex) of the exact bytes of the line before it, without its newline; the
//! first line's `prev` is the hash of the empty string. Loading a session
//! verifies the chain and refuses a ledger whose chain is broken, so editing,
//! inserting, deleting or reordering any line but the last is detected. Cutting
//! lines off the end, or editing the last line, leaves a valid chain: only a
//! head hash recorded elsewhere (quoted next to a result, committed to git)
//! catches that. `session_report` returns the head hash, the blake3 of the
//! last line. Ledgers written before the chain existed have no `prev` fields;
//! they still load, are reported as `unchained`, and stay unchained when
//! appended to.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use polars::prelude::{BooleanChunked, DataFrame, DataType, NewChunkedArray};
use serde::{Deserialize, Serialize};

use crate::core::{
    self, BacktestOutput, Dataset, MetricsOut, Provenance, StrategyInput, Workspace,
};

/// Environment variable that sets the ledger directory.
pub const LEDGER_DIR_ENV: &str = "SIGC_LEDGER_DIR";

/// Where session ledgers are written.
#[derive(Debug)]
pub struct Ledger {
    dir: PathBuf,
    /// Serialises read-check-append sequences, so two concurrent calls in
    /// one session cannot take the same trial number or both unseal.
    lock: Mutex<()>,
}

/// The default ledger directory: `$SIGC_LEDGER_DIR`, or `<root>/.sigc/ledger`.
pub fn default_ledger_dir(root: &Path) -> PathBuf {
    match std::env::var_os(LEDGER_DIR_ENV) {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => root.join(".sigc").join("ledger"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HoldoutSpec {
    /// First date of the holdout (`YYYY-MM-DD`). Research runs see only rows
    /// before it.
    pub start: String,
    /// Last date evaluated by `unseal_holdout` (inclusive); open-ended when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

/// Per-period return moments, as the deflated Sharpe ratio needs them.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct StatsRecord {
    pub n: usize,
    pub mean: f64,
    pub std: f64,
    pub skew: f64,
    /// Kurtosis (3 for a normal distribution), not excess kurtosis.
    pub kurt: f64,
    /// Per-period (not annualised) Sharpe ratio.
    pub sharpe: f64,
}

impl From<sig_runtime::ReturnStats> for StatsRecord {
    fn from(s: sig_runtime::ReturnStats) -> Self {
        StatsRecord {
            n: s.n,
            mean: s.mean,
            std: s.std,
            skew: s.skew,
            kurt: s.kurt,
            sharpe: s.sharpe,
        }
    }
}

impl From<StatsRecord> for sig_runtime::ReturnStats {
    fn from(s: StatsRecord) -> Self {
        sig_runtime::ReturnStats {
            n: s.n,
            mean: s.mean,
            std: s.std,
            skew: s.skew,
            kurt: s.kurt,
            sharpe: s.sharpe,
        }
    }
}

/// One recorded backtest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrialRecord {
    /// 1-based trial number within the session.
    pub trial: usize,
    pub at_unix: u64,
    pub file: Option<String>,
    pub provenance: Provenance,
    /// Return periods in the backtest.
    pub periods: usize,
    /// Rows removed from the data because they fall in the holdout.
    pub holdout_rows_excluded: usize,
    pub metrics: MetricsOut,
    pub stats: StatsRecord,
    /// Compact fixed-length sketch of the per-period return series used to
    /// estimate correlation across trials (absent on older ledgers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_sketch: Option<Vec<f64>>,
}

/// Metrics of the strategy on the holdout rows only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HoldoutMetrics {
    pub periods: usize,
    pub first_date: String,
    pub last_date: String,
    pub total_return: f64,
    /// Per-period Sharpe ratio x sqrt(periods_per_year).
    pub sharpe_ratio: f64,
    pub max_drawdown: f64,
    /// P[true Sharpe > 0] on the holdout returns.
    pub probabilistic_sharpe_ratio: f64,
    pub stats: StatsRecord,
}

/// The one-time holdout evaluation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UnsealRecord {
    pub at_unix: u64,
    pub file: Option<String>,
    pub provenance: Provenance,
    /// Trials recorded before the holdout was unsealed.
    pub trials_before_unseal: usize,
    /// The recorded trial with the same strategy source and dataset, if any.
    pub matches_trial: Option<usize>,
    pub holdout: HoldoutSpec,
    pub result: HoldoutMetrics,
}

/// The blake3 hash, as lowercase hex, that chains ledger lines.
pub fn line_hash(line: &str) -> String {
    blake3::hash(line.as_bytes()).to_hex().to_string()
}

/// The `prev` of a ledger's first line: the hash of the empty string.
pub fn chain_genesis() -> String {
    line_hash("")
}

/// A ledger line as written: `prev` first, then the event's own fields.
#[derive(Serialize)]
struct ChainedLine<'a> {
    prev: &'a str,
    #[serde(flatten)]
    event: &'a Event,
}

/// Serialise one ledger line (without its newline). `prev` is `None` only
/// when appending to a ledger written before the chain existed.
pub fn ledger_line(event: &Event, prev: Option<&str>) -> Result<String, String> {
    match prev {
        Some(prev) => serde_json::to_string(&ChainedLine { prev, event }),
        None => serde_json::to_string(event),
    }
    .map_err(|e| e.to_string())
}

/// Whether a ledger is hash-chained, and its head.
#[derive(Debug, Clone, PartialEq)]
pub struct ChainState {
    /// `true` when every line carries `prev`; `false` for a ledger written
    /// before the chain existed.
    pub chained: bool,
    /// blake3 of the last line: the value the next line's `prev` must hold.
    pub head: String,
}

impl ChainState {
    /// The `prev` for the next appended line: the head, or `None` for an
    /// unchained ledger, which stays unchained.
    pub fn prev(&self) -> Option<&str> {
        self.chained.then_some(self.head.as_str())
    }

    /// `chained` or `unchained`, as reports show it.
    pub fn label(&self) -> &'static str {
        if self.chained {
            "chained"
        } else {
            "unchained"
        }
    }
}

/// One line of a session ledger.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    SessionStarted {
        session_id: String,
        started_at_unix: u64,
        sigc_version: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        hypothesis: Option<String>,
        #[serde(default)]
        holdout: Option<HoldoutSpec>,
    },
    SessionStartedV2 {
        periods_per_year: u32,
        session_id: String,
        started_at_unix: u64,
        sigc_version: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        hypothesis: Option<String>,
        #[serde(default)]
        holdout: Option<HoldoutSpec>,
    },
    Trial(TrialRecord),
    HoldoutUnsealed(UnsealRecord),
}

/// A session, as rebuilt from its ledger.
#[derive(Debug, Clone)]
pub struct Session {
    pub periods_per_year: u32,
    pub id: String,
    pub started_at_unix: u64,
    pub name: Option<String>,
    pub hypothesis: Option<String>,
    pub holdout: Option<HoldoutSpec>,
    pub trials: Vec<TrialRecord>,
    pub unsealed: Option<UnsealRecord>,
    /// The ledger's hash chain, verified when the session was loaded.
    pub chain: ChainState,
}

/// Returned by `start_session`.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStarted {
    pub periods_per_year: u32,
    pub session_id: String,
    pub ledger: String,
    pub holdout: Option<HoldoutSpec>,
    pub note: String,
}

/// The `session` block of a `run_backtest` result.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TrialSummary {
    pub periods_per_year: u32,
    pub session_id: String,
    /// This run's trial number.
    pub trial: usize,
    /// Trials recorded in the session, including this one.
    pub trials_in_session: usize,
    /// Variance of the per-period Sharpe ratios of those trials.
    pub trial_sharpe_variance: f64,
    pub holdout: Option<HoldoutSpec>,
    pub holdout_rows_excluded: usize,
    pub ledger: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrialLine {
    pub trial: usize,
    pub strategy_hash: String,
    pub dataset: String,
    pub sharpe_ratio: f64,
    pub sharpe_per_period: f64,
    pub periods: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct BestTrial {
    pub trial: usize,
    pub strategy_hash: String,
    pub file: Option<String>,
    pub params: std::collections::BTreeMap<String, f64>,
    pub sharpe_ratio: f64,
    pub sharpe_per_period: f64,
    /// P[true Sharpe > 0], ignoring the search.
    pub probabilistic_sharpe_ratio: f64,
    /// P[true Sharpe > the best Sharpe expected by chance from the effective
    /// number of trials (or raw trials when return sketches are missing)].
    pub deflated_sharpe_ratio: f64,
    /// P[true Sharpe > the best Sharpe expected by chance from the raw trial
    /// count], shown alongside `deflated_sharpe_ratio` for comparison.
    pub deflated_sharpe_ratio_raw: f64,
}

/// Per-period return series stored in `<session_id>.returns.jsonl` next to the
/// main session ledger so the ledger stays compact and readable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrialReturnsRecord {
    pub trial: usize,
    pub data_blake3: String,
    pub start_date: String,
    pub end_date: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dates: Vec<String>,
    pub returns: Vec<f64>,
}

/// Probability of Backtest Overfitting (CSCV) summary for `session_report`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PboSummary {
    /// Probability in `[0, 1]` when available; `None` otherwise.
    pub probability: Option<f64>,
    /// Number of comparable trials evaluated in the largest group.
    pub trials_used: usize,
    /// Even number of CSCV partitions used (`n_splits`), or `0` when unavailable.
    pub splits_used: usize,
    /// Number of IS/OOS combinations evaluated, or `0` when unavailable.
    pub combinations: usize,
    /// Number of aligned return observations used per trial.
    pub periods_used: usize,
    /// Plain explanation when `probability` is `None`.
    pub unavailable_reason: Option<String>,
}

impl PboSummary {
    fn unavailable(trials_used: usize, reason: impl Into<String>) -> Self {
        Self {
            probability: None,
            trials_used,
            splits_used: 0,
            combinations: 0,
            periods_used: 0,
            unavailable_reason: Some(reason.into()),
        }
    }
}

/// Returned by `session_report`.
#[derive(Debug, Clone, Serialize)]
pub struct SessionReport {
    pub periods_per_year: u32,
    pub session_id: String,
    pub name: Option<String>,
    pub hypothesis: Option<String>,
    pub started_at_unix: u64,
    pub ledger: String,
    pub trials: usize,
    /// Correlation-adjusted effective trial count (`m^2 / ||R||_F^2`), or
    /// `trials` when sketches are missing or fewer than two trials exist.
    pub effective_trials: f64,
    /// `"effective"` when `deflated_sharpe_ratio` uses `effective_trials`,
    /// otherwise `"raw"`.
    pub deflated_trial_count_basis: String,
    /// Plain explanation of why `deflated_trial_count_basis` was chosen.
    pub deflated_trial_count_reason: String,
    pub distinct_strategies: usize,
    /// Sample variance of the trials' per-period Sharpe ratios (0 with
    /// fewer than two trials).
    pub trial_sharpe_variance: f64,
    /// Per-period Sharpe ratio expected by chance for the trial count used by
    /// `deflated_sharpe_ratio`.
    pub expected_max_sharpe_per_period: f64,
    /// Per-period Sharpe ratio expected by chance under the raw trial count.
    pub expected_max_sharpe_per_period_raw: f64,
    /// Probability of backtest overfitting (CSCV) across the largest group of
    /// comparable trials (same dataset blake3 and date range).
    pub pbo: PboSummary,
    pub best_trial: Option<BestTrial>,
    pub trial_list: Vec<TrialLine>,
    pub holdout: Option<HoldoutSpec>,
    pub holdout_state: String,
    pub holdout_result: Option<UnsealRecord>,
    /// `chained`, or `unchained` for a ledger written before the hash
    /// chain existed.
    pub ledger_chain: String,
    /// blake3 of the ledger's last line, which commits to every line before
    /// it. Quote it with the result; `None` for an unchained ledger.
    pub ledger_head: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub periods_per_year: u32,
    pub session_id: String,
    pub name: Option<String>,
    pub hypothesis: Option<String>,
    pub started_at_unix: u64,
    pub trials: usize,
    pub holdout_state: String,
    /// `chained` or `unchained`.
    pub ledger_chain: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkippedLedger {
    pub file: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionList {
    pub ledger_dir: String,
    pub sessions: Vec<SessionSummary>,
    pub skipped: Vec<SkippedLedger>,
}

/// Returned by `unseal_holdout`.
#[derive(Debug, Clone, Serialize)]
pub struct UnsealOutput {
    pub periods_per_year: u32,
    pub session_id: String,
    pub record: UnsealRecord,
    /// The session's deflated Sharpe ratio for its best research trial, for
    /// comparison with the holdout result.
    pub research_best_deflated_sharpe_ratio: Option<f64>,
    pub note: String,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn holdout_state(session: &Session) -> &'static str {
    match (&session.holdout, &session.unsealed) {
        (None, _) => "none",
        (Some(_), None) => "sealed",
        (Some(_), Some(_)) => "unsealed",
    }
}

/// Whether `s` is an ISO date, `YYYY-MM-DD`.
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The `date` column as `YYYY-MM-DD` strings. A holdout is defined by date,
/// so a panel without real dates cannot have one.
fn iso_dates(df: &DataFrame) -> Result<Vec<String>, String> {
    let no_dates = "the dataset has no ISO `date` column (YYYY-MM-DD), so the holdout \
                    cannot be enforced. Use dataset 'sample' or 'declared' with dated data; \
                    the synthetic panel has bar numbers, not dates.";
    let col = df.column("date").map_err(|_| no_dates.to_string())?;
    let as_str = col
        .as_materialized_series()
        .cast(&DataType::String)
        .map_err(|_| no_dates.to_string())?;
    let ca = as_str.str().map_err(|_| no_dates.to_string())?;
    let dates: Vec<String> = ca
        .into_iter()
        .map(|d| d.unwrap_or("").chars().take(10).collect())
        .collect();
    if dates.iter().all(|d| is_iso_date(d)) {
        Ok(dates)
    } else {
        Err(no_dates.to_string())
    }
}

fn filter_rows(df: &DataFrame, keep: &[bool]) -> Result<DataFrame, String> {
    let mask = BooleanChunked::from_slice("keep".into(), keep);
    df.filter(&mask).map_err(|e| e.to_string())
}

/// Sample variance (n - 1); 0 with fewer than two values.
fn sample_variance(xs: &[f64]) -> f64 {
    let n = xs.len();
    if n < 2 {
        return 0.0;
    }
    let mean = xs.iter().sum::<f64>() / n as f64;
    xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64
}

fn trial_dates(report: &sig_types::BacktestReport, prices: &DataFrame) -> Vec<String> {
    let expected = report.returns_series.len();
    if expected == 0 {
        return Vec::new();
    }
    if let Some(pos) = &report.positions {
        if pos.dates.len() == expected && pos.dates.iter().all(|d| !d.is_empty()) {
            return pos
                .dates
                .iter()
                .map(|d| d.chars().take(10).collect())
                .collect();
        }
    }
    if let Ok(col) = prices.column("date") {
        if col.len() == expected {
            if let Ok(as_str) = col.as_materialized_series().cast(&DataType::String) {
                if let Ok(ca) = as_str.str() {
                    let dates: Vec<String> = ca
                        .into_iter()
                        .map(|d| d.unwrap_or("").chars().take(10).collect())
                        .collect();
                    if dates.iter().all(|d| !d.is_empty()) {
                        return dates;
                    }
                }
            }
        }
    }
    Vec::new()
}

fn choose_pbo_splits(t_len: usize) -> Option<usize> {
    [10, 8, 6, 4, 2].into_iter().find(|&s| t_len >= s * 2)
}

fn unreadable_sidecar_note(bad_lines: &[usize]) -> Option<String> {
    match bad_lines {
        [] => None,
        [line] => Some(format!(
            "1 trial's returns could not be read (sidecar line {line})"
        )),
        lines => {
            let joined = lines
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!(
                "{} trials' returns could not be read (sidecar lines {joined})",
                lines.len()
            ))
        }
    }
}

fn with_bad_lines(reason: impl Into<String>, bad_lines: &[usize]) -> String {
    let base = reason.into();
    match unreadable_sidecar_note(bad_lines) {
        Some(note) => format!("{base}; {note}"),
        None => base,
    }
}

fn compute_session_pbo(
    trials: &[TrialRecord],
    returns_map: &std::collections::BTreeMap<usize, TrialReturnsRecord>,
    bad_lines: &[usize],
) -> PboSummary {
    if trials.len() < 2 {
        return PboSummary::unavailable(
            trials.len(),
            with_bad_lines("fewer than two trials recorded", bad_lines),
        );
    }
    if returns_map.is_empty() {
        let msg = if let Some(note) = unreadable_sidecar_note(bad_lines) {
            format!("no readable per-period return series in the sidecar; {note}")
        } else {
            "ledger has no per-period return sidecar (<session_id>.returns.jsonl); \
             PBO is unavailable for legacy ledgers"
                .to_string()
        };
        return PboSummary::unavailable(0, msg);
    }

    type GroupKey<'a> = (&'a str, &'a str, &'a str);
    let mut groups: std::collections::BTreeMap<GroupKey<'_>, Vec<&TrialReturnsRecord>> =
        std::collections::BTreeMap::new();
    let mut matched_trials = 0usize;
    for t in trials {
        let Some(rec) = returns_map.get(&t.trial) else {
            continue;
        };
        if rec.data_blake3 != t.provenance.data.blake3
            || rec.start_date != t.provenance.start_date
            || rec.end_date != t.provenance.end_date
        {
            continue;
        }
        if rec.returns.is_empty() || !rec.returns.iter().all(|v| v.is_finite()) {
            continue;
        }
        matched_trials += 1;
        groups
            .entry((
                t.provenance.data.blake3.as_str(),
                t.provenance.start_date.as_str(),
                t.provenance.end_date.as_str(),
            ))
            .or_default()
            .push(rec);
    }

    if matched_trials < 2 {
        return PboSummary::unavailable(
            matched_trials,
            with_bad_lines(
                "fewer than two trials have finite per-period return series in the sidecar",
                bad_lines,
            ),
        );
    }

    let Some(group) = groups.into_values().max_by(|a, b| {
        a.len()
            .cmp(&b.len())
            .then_with(|| b[0].trial.cmp(&a[0].trial))
    }) else {
        return PboSummary::unavailable(
            0,
            with_bad_lines("no comparable trial groups found", bad_lines),
        );
    };

    if group.len() < 2 {
        return PboSummary::unavailable(
            group.len(),
            with_bad_lines(
                "fewer than two comparable trials share the same dataset (blake3) and date range",
                bad_lines,
            ),
        );
    }

    let all_dated = group
        .iter()
        .all(|r| !r.dates.is_empty() && r.dates.len() == r.returns.len());
    let (matrix, trials_used): (Vec<Vec<f64>>, usize) = if all_dated {
        let mut maps = Vec::with_capacity(group.len());
        let mut unique_ok = true;
        for r in &group {
            let mut m = std::collections::BTreeMap::new();
            for (d, &v) in r.dates.iter().zip(&r.returns) {
                m.insert(d.as_str(), v);
            }
            if m.len() != r.dates.len() {
                unique_ok = false;
                break;
            }
            maps.push(m);
        }
        if unique_ok {
            let mut common: Vec<&str> = maps[0].keys().copied().collect();
            for m in &maps[1..] {
                common.retain(|d| m.contains_key(d));
            }
            let mat: Vec<Vec<f64>> = maps
                .iter()
                .map(|m| common.iter().map(|d| m[d]).collect())
                .collect();
            let used = mat.len();
            (mat, used)
        } else {
            let len = group[0].returns.len();
            if !group.iter().all(|r| r.returns.len() == len) {
                return PboSummary::unavailable(
                    group.len(),
                    "comparable trials contain duplicate dates and mismatched return lengths",
                );
            }
            let mat: Vec<Vec<f64>> = group.iter().map(|r| r.returns.clone()).collect();
            let used = mat.len();
            (mat, used)
        }
    } else {
        let len = group[0].returns.len();
        if !group.iter().all(|r| r.returns.len() == len) {
            return PboSummary::unavailable(
                group.len(),
                "comparable trials have mismatched return-series lengths and no dates to align on",
            );
        }
        let mat: Vec<Vec<f64>> = group.iter().map(|r| r.returns.clone()).collect();
        let used = mat.len();
        (mat, used)
    };

    let t_len = matrix[0].len();
    let Some(n_splits) = choose_pbo_splits(t_len) else {
        return PboSummary::unavailable(
            trials_used,
            format!("fewer than 4 aligned return observations ({t_len}) for CSCV splits"),
        );
    };

    match sig_runtime::pbo_cscv(&matrix, n_splits) {
        Ok(res) => PboSummary {
            probability: Some(res.pbo),
            trials_used,
            splits_used: n_splits,
            combinations: res.n_combinations,
            periods_used: t_len,
            unavailable_reason: None,
        },
        Err(e) => PboSummary::unavailable(trials_used, format!("pbo_cscv failed: {e}")),
    }
}

impl Ledger {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Ledger {
            dir: dir.into(),
            lock: Mutex::new(()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Return `true` if `id` is a safe session identifier (no separators, dots, or escapes).
    pub fn is_valid_session_id(id: &str) -> bool {
        valid_session_id(id)
    }

    /// Read a verified session's raw JSON Lines ledger strictly inside `self.dir`.
    /// Read-only: refuses invalid ids, symlinks/paths escaping `self.dir`, and broken chains.
    pub fn read_jsonl(&self, id: &str) -> Result<String, String> {
        let candidate = self.path(id)?;
        let canon_dir = std::fs::canonicalize(&self.dir)
            .map_err(|e| format!("cannot access ledger dir '{}': {e}", self.dir.display()))?;
        let canon_file = std::fs::canonicalize(&candidate)
            .map_err(|e| format!("cannot open session '{id}': {e}"))?;
        if !canon_file.starts_with(&canon_dir) || !canon_file.is_file() {
            return Err(format!("session '{id}' is outside the ledger directory"));
        }
        // Verify hash-chain integrity before serving raw lines.
        let _ = self.load(id)?;
        std::fs::read_to_string(&canon_file)
            .map_err(|e| format!("cannot read ledger '{}': {e}", canon_file.display()))
    }

    fn path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_session_id(id) {
            return Err(format!("'{id}' is not a session id"));
        }
        Ok(self.dir.join(format!("{id}.jsonl")))
    }

    fn returns_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_session_id(id) {
            return Err(format!("'{id}' is not a session id"));
        }
        Ok(self.dir.join(format!("{id}.returns.jsonl")))
    }

    fn append_returns(&self, id: &str, record: &TrialReturnsRecord) -> Result<(), String> {
        let path = self.returns_path(id)?;
        let mut line = serde_json::to_string(record).map_err(|e| e.to_string())?;
        line.push('\n');
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("cannot write returns sidecar '{}': {e}", path.display()))?;
        f.write_all(line.as_bytes())
            .and_then(|_| f.sync_data())
            .map_err(|e| format!("cannot write returns sidecar '{}': {e}", path.display()))
    }

    fn load_returns(
        &self,
        id: &str,
    ) -> Result<
        (
            std::collections::BTreeMap<usize, TrialReturnsRecord>,
            Vec<usize>,
        ),
        String,
    > {
        let path = self.returns_path(id)?;
        let mut out = std::collections::BTreeMap::new();
        let mut bad_lines = Vec::new();
        if !path.is_file() {
            return Ok((out, bad_lines));
        }
        let canon_dir = std::fs::canonicalize(&self.dir)
            .map_err(|e| format!("cannot access ledger dir '{}': {e}", self.dir.display()))?;
        let canon_file = std::fs::canonicalize(&path)
            .map_err(|e| format!("cannot open returns sidecar '{id}': {e}"))?;
        if !canon_file.starts_with(&canon_dir) || !canon_file.is_file() {
            return Err(format!(
                "returns sidecar for session '{id}' is outside the ledger directory"
            ));
        }
        let raw = std::fs::read_to_string(&canon_file).map_err(|e| {
            format!(
                "cannot read returns sidecar '{}': {e}",
                canon_file.display()
            )
        })?;
        for (idx, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<TrialReturnsRecord>(line) {
                Ok(rec) => {
                    out.insert(rec.trial, rec);
                }
                Err(_) => {
                    bad_lines.push(idx + 1);
                }
            }
        }
        Ok((out, bad_lines))
    }

    // Serialize the entire read/check/append transaction across server instances.
    // Dropping the handle also releases the OS lock on an early return.
    fn lock_session(&self, id: &str) -> Result<std::fs::File, String> {
        // Windows locks are mandatory. Keep the ledger accessible to load and
        // append, and retain the sidecar so waiters always lock the same file.
        let ledger = self.path(id)?;
        if !ledger.is_file() {
            return Err(format!("cannot open session '{id}': missing ledger"));
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(ledger.with_extension("lock"))
            .map_err(|e| format!("cannot open lock for session '{id}': {e}"))?;
        fs2::FileExt::lock_exclusive(&file)
            .map_err(|e| format!("cannot lock session '{id}': {e}"))?;
        Ok(file)
    }

    /// Append one event. `prev` is the current head for a chained ledger,
    /// the genesis hash for a new one, and `None` for an unchained ledger.
    fn append(&self, id: &str, event: &Event, prev: Option<&str>) -> Result<(), String> {
        let path = self.path(id)?;
        let mut line = ledger_line(event, prev)?;
        line.push('\n');
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("cannot write ledger '{}': {e}", path.display()))?;
        f.write_all(line.as_bytes())
            .and_then(|_| f.sync_data())
            .map_err(|e| format!("cannot write ledger '{}': {e}", path.display()))
    }

    /// Rebuild a session from its ledger file, verifying its hash chain.
    /// Read-only: a broken chain is an error, never repaired.
    pub fn load(&self, id: &str) -> Result<Session, String> {
        let path = self.path(id)?;
        let text = std::fs::read_to_string(&path).map_err(|_| {
            format!(
                "no session '{id}' in {} (start one with start_session)",
                self.dir.display()
            )
        })?;
        let mut session: Option<Session> = None;
        // `None` until the first line says whether the ledger is chained.
        let mut chained: Option<bool> = None;
        let mut head = chain_genesis();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let at = || format!("{}:{}", path.display(), i + 1);
            let mut value: serde_json::Value = serde_json::from_str(line)
                .map_err(|e| format!("{}: corrupt ledger line: {e}", at()))?;
            let prev = match value.as_object_mut().and_then(|o| o.remove("prev")) {
                None => None,
                Some(serde_json::Value::String(p)) => Some(p),
                Some(_) => {
                    return Err(format!(
                        "{}: corrupt ledger line: `prev` is not a string",
                        at()
                    ))
                }
            };
            match (chained, prev) {
                (None, None) => chained = Some(false),
                (Some(false), None) => {}
                (None | Some(true), Some(p)) => {
                    if p != head {
                        let what = if chained.is_none() {
                            "the first line's `prev` is not the hash of the empty string, so \
                             lines were deleted from the start"
                        } else {
                            "`prev` does not match the hash of the line before it, so a line \
                             was edited, inserted, deleted or moved"
                        };
                        return Err(format!(
                            "{}: ledger hash chain broken: {what}. The ledger cannot be trusted.",
                            at()
                        ));
                    }
                    chained = Some(true);
                }
                (Some(true), None) | (Some(false), Some(_)) => {
                    return Err(format!(
                        "{}: ledger hash chain broken: chained and unchained lines are mixed. \
                         The ledger cannot be trusted.",
                        at()
                    ))
                }
            }
            head = line_hash(line);
            let event: Event = serde_json::from_value(value)
                .map_err(|e| format!("{}: corrupt ledger line: {e}", at()))?;
            // Non-default headers must be rejected by pre-frequency readers.
            let (event, periods_per_year) = match event {
                Event::SessionStartedV2 {
                    periods_per_year,
                    session_id,
                    started_at_unix,
                    sigc_version,
                    name,
                    hypothesis,
                    holdout,
                } => {
                    if periods_per_year == 0 {
                        return Err("invalid ledger periods_per_year".into());
                    }
                    (
                        Event::SessionStarted {
                            session_id,
                            started_at_unix,
                            sigc_version,
                            name,
                            hypothesis,
                            holdout,
                        },
                        periods_per_year,
                    )
                }
                other => (other, core::default_periods()),
            };
            match (event, session.as_mut()) {
                (
                    Event::SessionStarted {
                        session_id,
                        started_at_unix,
                        name,
                        hypothesis,
                        holdout,
                        ..
                    },
                    None,
                ) => {
                    session = Some(Session {
                        periods_per_year,
                        id: session_id,
                        started_at_unix,
                        name,
                        hypothesis,
                        holdout,
                        trials: Vec::new(),
                        unsealed: None,
                        chain: ChainState {
                            chained: false,
                            head: String::new(),
                        },
                    })
                }
                (Event::Trial(t), Some(s))
                    if t.provenance.periods_per_year != s.periods_per_year =>
                {
                    return Err(format!("{}: conflicting periods_per_year in trial", at()));
                }
                (Event::HoldoutUnsealed(u), Some(s))
                    if u.provenance.periods_per_year != s.periods_per_year =>
                {
                    return Err(format!("{}: conflicting periods_per_year in holdout", at()));
                }
                (Event::Trial(t), Some(s)) => s.trials.push(t),
                (Event::HoldoutUnsealed(u), Some(s)) => s.unsealed = Some(u),
                _ => {
                    return Err(format!(
                        "{}:{}: unexpected event order",
                        path.display(),
                        i + 1
                    ))
                }
            }
        }
        let mut session = session.ok_or_else(|| format!("{}: empty ledger", path.display()))?;
        session.chain = ChainState {
            chained: chained == Some(true),
            head,
        };
        Ok(session)
    }

    pub fn list(&self) -> Result<SessionList, String> {
        let mut out = SessionList {
            ledger_dir: self.dir.display().to_string(),
            sessions: Vec::new(),
            skipped: Vec::new(),
        };
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => {
                return Err(format!(
                    "cannot read ledger dir '{}': {e}",
                    self.dir.display()
                ))
            }
        };
        for entry in entries {
            let path = entry
                .map_err(|e| format!("cannot read ledger dir '{}': {e}", self.dir.display()))?
                .path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".returns.jsonl"))
            {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            match self.load(id) {
                Ok(session) => out.sessions.push(SessionSummary {
                    periods_per_year: session.periods_per_year,
                    holdout_state: holdout_state(&session).to_string(),
                    ledger_chain: session.chain.label().to_string(),
                    trials: session.trials.len(),
                    session_id: session.id,
                    name: session.name,
                    hypothesis: session.hypothesis,
                    started_at_unix: session.started_at_unix,
                }),
                Err(error) => out.skipped.push(SkippedLedger {
                    file: path.display().to_string(),
                    error,
                }),
            }
        }
        out.sessions.sort_by(|a, b| {
            b.started_at_unix
                .cmp(&a.started_at_unix)
                .then_with(|| b.session_id.cmp(&a.session_id))
        });
        out.skipped.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(out)
    }

    /// Open a new session.
    pub fn start(
        &self,
        name: Option<String>,
        hypothesis: Option<String>,
        holdout_start: Option<String>,
        holdout_end: Option<String>,
    ) -> Result<SessionStarted, String> {
        self.start_with_periods(name, hypothesis, holdout_start, holdout_end, None)
    }
    pub fn start_with_periods(
        &self,
        name: Option<String>,
        hypothesis: Option<String>,
        holdout_start: Option<String>,
        holdout_end: Option<String>,
        requested: Option<u32>,
    ) -> Result<SessionStarted, String> {
        let periods_per_year = requested.unwrap_or_else(core::default_periods);
        if periods_per_year == 0 {
            return Err("periods_per_year must be positive".into());
        }
        let holdout = match (holdout_start, holdout_end) {
            (None, None) => None,
            (None, Some(_)) => return Err("holdout_end needs holdout_start".into()),
            (Some(start), end) => {
                for d in std::iter::once(&start).chain(end.iter()) {
                    if !is_iso_date(d) {
                        return Err(format!("'{d}' is not a date (use YYYY-MM-DD)"));
                    }
                }
                if let Some(e) = &end {
                    if e < &start {
                        return Err(format!("holdout_end {e} is before holdout_start {start}"));
                    }
                }
                Some(HoldoutSpec { start, end })
            }
        };
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("cannot create ledger dir '{}': {e}", self.dir.display()))?;

        let _guard = self.lock.lock().map_err(|_| "ledger lock poisoned")?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let mut h = blake3::Hasher::new();
        h.update(&now.as_nanos().to_le_bytes());
        h.update(&std::process::id().to_le_bytes());
        h.update(self.dir.to_string_lossy().as_bytes());
        let id = format!("s{}-{}", now.as_secs(), &h.finalize().to_hex()[..8]);
        if self.path(&id)?.exists() {
            return Err("session id collision; try again".into());
        }
        let session_id = id.clone();
        let started_at_unix = now.as_secs();
        let sigc_version = env!("CARGO_PKG_VERSION").to_string();
        let header = if periods_per_year == core::default_periods() {
            Event::SessionStarted {
                session_id,
                started_at_unix,
                sigc_version,
                name,
                hypothesis,
                holdout: holdout.clone(),
            }
        } else {
            Event::SessionStartedV2 {
                periods_per_year,
                session_id,
                started_at_unix,
                sigc_version,
                name,
                hypothesis,
                holdout: holdout.clone(),
            }
        };
        self.append(&id, &header, Some(&chain_genesis()))?;
        let note = match &holdout {
            Some(h) => format!(
                "Pass session_id to run_backtest. Every backtest in this session is recorded \
                 and counted. Rows dated {} or later are sealed: backtests never see them, and \
                 a strategy whose backtest range reaches into them is refused. Call \
                 session_report for the deflated Sharpe ratio across all trials, and \
                 unseal_holdout once, at the end, to test one final strategy on the holdout.",
                h.start
            ),
            None => "Pass session_id to run_backtest. Every backtest in this session is \
                     recorded and counted; call session_report for the deflated Sharpe ratio \
                     across all trials. This session has no holdout."
                .to_string(),
        };
        Ok(SessionStarted {
            periods_per_year,
            ledger: self.path(&id)?.display().to_string(),
            session_id: id,
            holdout,
            note,
        })
    }

    /// Run a backtest inside a session and record it as a trial.
    pub fn backtest(
        &self,
        id: &str,
        ws: &Workspace,
        input: &StrategyInput,
        dataset: Dataset,
        trials_floor: usize,
    ) -> Result<BacktestOutput, String> {
        self.backtest_with_periods(id, ws, input, dataset, trials_floor, None)
    }
    pub fn backtest_with_periods(
        &self,
        id: &str,
        ws: &Workspace,
        input: &StrategyInput,
        dataset: Dataset,
        trials_floor: usize,
        requested: Option<u32>,
    ) -> Result<BacktestOutput, String> {
        let _guard = self.lock.lock().map_err(|_| "ledger lock poisoned")?;
        let _file_guard = self.lock_session(id)?;
        let session = self.load(id)?;
        if session.unsealed.is_some() {
            return Err(format!(
                "session '{id}' is closed: its holdout was unsealed, so further trials \
                 would no longer be honest research. Start a new session."
            ));
        }

        let basis = session.periods_per_year;
        if requested.is_some_and(|n| n != basis) {
            return Err("conflicting periods_per_year for session".into());
        }
        let mut prep = core::prepare(ws, input, dataset, true, Some(basis))?;
        let mut excluded = 0;
        let mut last_research_date = None;
        if let Some(h) = &session.holdout {
            if let Some(p) = &prep.ir.metadata.portfolio {
                let has_range = p.start_date.is_some() || p.end_date.is_some();
                let reaches = p.end_date.as_deref().is_none_or(|e| e >= h.start.as_str());
                if has_range && reaches {
                    return Err(format!(
                        "refused: the strategy's backtest range ({} to {}) reaches into the \
                             sealed holdout, which starts {}. End the range before {} or omit \
                             the `backtest from .. to ..` line to use all research data.",
                        p.start_date.as_deref().unwrap_or("start of data"),
                        p.end_date.as_deref().unwrap_or("end of data"),
                        h.start,
                        h.start
                    ));
                }
            }
            let dates = iso_dates(&prep.prices)?;
            let keep: Vec<bool> = dates
                .iter()
                .map(|d| d.as_str() < h.start.as_str())
                .collect();
            excluded = keep.iter().filter(|k| !**k).count();
            last_research_date = dates
                .iter()
                .zip(&keep)
                .rfind(|(_, k)| **k)
                .map(|(d, _)| d.clone());
            if excluded > 0 {
                prep.prices = filter_rows(&prep.prices, &keep)?;
            }
            if prep.prices.height() < 2 {
                return Err(format!(
                    "refused: fewer than two rows of the dataset fall before the holdout \
                     ({}), so there is nothing to research on",
                    h.start
                ));
            }
        }

        let report = core::execute_at(&prep.plan, prep.prices.clone(), basis)?;
        let stats: StatsRecord =
            sig_runtime::ReturnStats::from_returns(&report.returns_series).into();
        let return_sketch = Some(sig_runtime::sketch_returns(
            &report.returns_series,
            sig_runtime::RETURN_SKETCH_LEN,
        ));
        let trial = session.trials.len() + 1;
        let record = TrialRecord {
            trial,
            at_unix: now_unix(),
            file: prep.file.as_ref().map(|p| p.display().to_string()),
            provenance: prep.provenance.clone(),
            periods: report.returns_series.len(),
            holdout_rows_excluded: excluded,
            metrics: core::metrics_out(&report.metrics),
            stats,
            return_sketch,
        };
        let returns_record = TrialReturnsRecord {
            trial,
            data_blake3: prep.provenance.data.blake3.clone(),
            start_date: prep.provenance.start_date.clone(),
            end_date: prep.provenance.end_date.clone(),
            dates: trial_dates(&report, &prep.prices),
            returns: report.returns_series.clone(),
        };
        // Write sidecar before committing the hash-chained ledger event so every
        // committed trial has its per-period return series available for PBO.
        self.append_returns(id, &returns_record)?;
        self.append(id, &Event::Trial(record), session.chain.prev())?;

        let mut sharpes: Vec<f64> = session.trials.iter().map(|t| t.stats.sharpe).collect();
        sharpes.push(stats.sharpe);
        let variance = sample_variance(&sharpes);
        let mut info = prep.info;
        info.rows = info.rows.saturating_sub(excluded);
        if excluded > 0 {
            info.last_date = last_research_date;
        }
        let weights = core::weight_rows(&report);
        let weights_total_rows = weights.len();
        Ok(BacktestOutput {
            file: prep.file.map(|p| p.display().to_string()),
            dataset: info,
            periods: report.returns_series.len(),
            metrics: core::metrics_out(&report.metrics),
            rigor: core::rigor_at(
                &report.returns_series,
                trial.max(trials_floor),
                variance,
                basis,
            ),
            provenance: prep.provenance,
            session: Some(TrialSummary {
                periods_per_year: session.periods_per_year,
                session_id: id.to_string(),
                trial,
                trials_in_session: trial,
                trial_sharpe_variance: variance,
                holdout: session.holdout.clone(),
                holdout_rows_excluded: excluded,
                ledger: self.path(id)?.display().to_string(),
            }),
            provenance_hash: report.plan_hash.clone(),
            weights,
            weights_total_rows,
            weights_truncated: false,
            note: core::BACKTEST_NOTE.into(),
        })
    }

    /// Summarise a session: trial count, Sharpe variance, and the deflated
    /// Sharpe ratio of the best trial.
    pub fn report(&self, id: &str) -> Result<SessionReport, String> {
        let session = self.load(id)?;
        let sharpes: Vec<f64> = session.trials.iter().map(|t| t.stats.sharpe).collect();
        let n = sharpes.len();
        let variance = sample_variance(&sharpes);
        let sketches: Option<Vec<&[f64]>> = session
            .trials
            .iter()
            .map(|t| t.return_sketch.as_deref())
            .collect();
        let (effective_trials, deflated_trial_count_basis, deflated_trial_count_reason) = if n < 2 {
            (
                n as f64,
                "raw".to_string(),
                "fewer than two trials recorded; no cross-trial correlation exists".to_string(),
            )
        } else if let Some(series) = sketches {
            match sig_runtime::effective_num_trials(&series) {
                Some(eff) => (
                    eff,
                    "effective".to_string(),
                    "correlation-adjusted participation ratio (m^2 / ||R||_F^2) over \
                         per-trial return sketches"
                        .to_string(),
                ),
                None => (
                    n as f64,
                    "raw".to_string(),
                    "return sketches lacked at least two aligned observations; fell back to \
                         raw trial count"
                        .to_string(),
                ),
            }
        } else {
            (
                n as f64,
                "raw".to_string(),
                "older ledger lacks per-trial return sketches; fell back to raw trial count"
                    .to_string(),
            )
        };
        let expected_max_eff = sig_runtime::expected_max_sharpe_eff(variance, effective_trials);
        let expected_max_raw = sig_runtime::expected_max_sharpe(variance, n);
        let (returns_map, bad_sidecar_lines) = self.load_returns(id)?;
        let pbo = compute_session_pbo(&session.trials, &returns_map, &bad_sidecar_lines);
        let best = session
            .trials
            .iter()
            .filter(|t| t.stats.sharpe.is_finite())
            .max_by(|a, b| a.stats.sharpe.total_cmp(&b.stats.sharpe))
            .map(|t| {
                let stats: sig_runtime::ReturnStats = t.stats.into();
                BestTrial {
                    trial: t.trial,
                    strategy_hash: t.provenance.strategy_hash.clone(),
                    file: t.file.clone(),
                    params: t.provenance.params.clone(),
                    sharpe_ratio: t.metrics.sharpe_ratio,
                    sharpe_per_period: t.stats.sharpe,
                    probabilistic_sharpe_ratio: sig_runtime::probabilistic_sharpe_ratio(
                        &stats, 0.0,
                    ),
                    deflated_sharpe_ratio: sig_runtime::deflated_sharpe_ratio_eff(
                        &stats,
                        effective_trials,
                        variance,
                    ),
                    deflated_sharpe_ratio_raw: sig_runtime::deflated_sharpe_ratio(
                        &stats, n, variance,
                    ),
                }
            });
        let mut hashes: Vec<&str> = session
            .trials
            .iter()
            .map(|t| t.provenance.strategy_hash.as_str())
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        let holdout_state = holdout_state(&session).to_string();
        Ok(SessionReport {
            periods_per_year: session.periods_per_year,
            session_id: session.id.clone(),
            name: session.name.clone(),
            hypothesis: session.hypothesis.clone(),
            started_at_unix: session.started_at_unix,
            ledger: self.path(id)?.display().to_string(),
            trials: n,
            effective_trials,
            deflated_trial_count_basis,
            deflated_trial_count_reason,
            distinct_strategies: hashes.len(),
            trial_sharpe_variance: variance,
            expected_max_sharpe_per_period: expected_max_eff,
            expected_max_sharpe_per_period_raw: expected_max_raw,
            pbo,
            best_trial: best,
            trial_list: session
                .trials
                .iter()
                .map(|t| TrialLine {
                    trial: t.trial,
                    strategy_hash: t.provenance.strategy_hash.clone(),
                    dataset: t.provenance.dataset.clone(),
                    sharpe_ratio: t.metrics.sharpe_ratio,
                    sharpe_per_period: t.stats.sharpe,
                    periods: t.periods,
                })
                .collect(),
            holdout: session.holdout.clone(),
            holdout_state,
            holdout_result: session.unsealed.clone(),
            ledger_chain: session.chain.label().to_string(),
            ledger_head: session.chain.chained.then(|| session.chain.head.clone()),
            note: if session.chain.chained {
                "The deflated Sharpe ratio uses effective_trials when every trial carries a \
                 return_sketch (falling back to raw trials otherwise) and the variance of \
                 per-period Sharpe ratios. Quote deflated_sharpe_ratio alongside \
                 deflated_sharpe_ratio_raw, trials, effective_trials, and ledger_head. \
                 ledger_head commits to every line of the ledger; anyone holding it can tell \
                 if trials are later removed or edited. Trials run outside the session are \
                 not counted."
            } else {
                "The deflated Sharpe ratio uses effective_trials when every trial carries a \
                 return_sketch (falling back to raw trials otherwise) and the variance of \
                 per-period Sharpe ratios. Quote deflated_sharpe_ratio alongside \
                 deflated_sharpe_ratio_raw, trials, and effective_trials. Trials run outside \
                 the session are not counted. This ledger predates the hash chain, so edits \
                 to it cannot be detected; start a new session for a chained ledger."
            }
            .into(),
        })
    }

    /// Evaluate one strategy on the sealed holdout. Allowed once per
    /// session; the result is recorded and the session is closed.
    pub fn unseal(
        &self,
        id: &str,
        ws: &Workspace,
        input: &StrategyInput,
        dataset: Dataset,
    ) -> Result<UnsealOutput, String> {
        self.unseal_with_periods(id, ws, input, dataset, None)
    }
    pub fn unseal_with_periods(
        &self,
        id: &str,
        ws: &Workspace,
        input: &StrategyInput,
        dataset: Dataset,
        requested: Option<u32>,
    ) -> Result<UnsealOutput, String> {
        let _guard = self.lock.lock().map_err(|_| "ledger lock poisoned")?;
        let _file_guard = self.lock_session(id)?;
        let session = self.load(id)?;
        let Some(holdout) = session.holdout.clone() else {
            return Err(format!("session '{id}' has no holdout to unseal"));
        };
        if let Some(u) = &session.unsealed {
            return Err(format!(
                "the holdout of session '{id}' was already unsealed (at unix time {}); \
                 it can be unsealed only once. Its result is in session_report.",
                u.at_unix
            ));
        }

        // Warm-up uses research rows; only holdout rows are scored. The
        // strategy's own date range is not applied here.
        let basis = session.periods_per_year;
        if requested.is_some_and(|n| n != basis) {
            return Err("conflicting periods_per_year for session".into());
        }
        let mut prep = core::prepare(ws, input, dataset, false, Some(basis))?;
        let dates = iso_dates(&prep.prices)?;
        let end = holdout.end.as_deref();
        let keep: Vec<bool> = dates
            .iter()
            .map(|d| end.is_none_or(|e| d.as_str() <= e))
            .collect();
        let dates: Vec<String> = dates
            .into_iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(d, _)| d)
            .collect();
        prep.prices = filter_rows(&prep.prices, &keep)?;
        let in_holdout: Vec<bool> = dates
            .iter()
            .map(|d| d.as_str() >= holdout.start.as_str())
            .collect();
        let holdout_rows = in_holdout.iter().filter(|b| **b).count();
        if holdout_rows < 2 {
            // Nothing was evaluated, so the holdout stays sealed.
            return Err(format!(
                "the dataset has {holdout_rows} row(s) in the holdout ({} to {}); at least 2 \
                 are needed. The holdout is still sealed.",
                holdout.start,
                holdout.end.as_deref().unwrap_or("end of data")
            ));
        }

        let report = core::execute_at(&prep.plan, prep.prices, basis)?;
        let returns: Vec<f64> = report
            .returns_series
            .iter()
            .zip(&in_holdout)
            .filter(|(_, h)| **h)
            .map(|(r, _)| *r)
            .collect();
        let held_dates: Vec<&String> = dates
            .iter()
            .zip(&in_holdout)
            .filter(|(_, h)| **h)
            .map(|(d, _)| d)
            .collect();
        let stats = sig_runtime::ReturnStats::from_returns(&returns);
        let (mut equity, mut peak, mut max_dd) = (1.0f64, 1.0f64, 0.0f64);
        for r in &returns {
            equity *= 1.0 + r;
            peak = peak.max(equity);
            max_dd = max_dd.max(1.0 - equity / peak);
        }
        let result = HoldoutMetrics {
            periods: returns.len(),
            first_date: held_dates
                .first()
                .map(|d| d.to_string())
                .unwrap_or_default(),
            last_date: held_dates.last().map(|d| d.to_string()).unwrap_or_default(),
            total_return: equity - 1.0,
            sharpe_ratio: stats.sharpe * f64::from(basis).sqrt(),
            max_drawdown: max_dd,
            probabilistic_sharpe_ratio: sig_runtime::probabilistic_sharpe_ratio(&stats, 0.0),
            stats: stats.into(),
        };
        let matches_trial = session
            .trials
            .iter()
            .rev()
            .find(|t| {
                t.provenance.strategy_hash == prep.provenance.strategy_hash
                    && t.provenance.dataset == prep.provenance.dataset
            })
            .map(|t| t.trial);
        let record = UnsealRecord {
            at_unix: now_unix(),
            file: prep.file.as_ref().map(|p| p.display().to_string()),
            provenance: prep.provenance,
            trials_before_unseal: session.trials.len(),
            matches_trial,
            holdout,
            result,
        };
        self.append(
            id,
            &Event::HoldoutUnsealed(record.clone()),
            session.chain.prev(),
        )?;
        drop(_guard);
        let research = self.report(id)?;
        Ok(UnsealOutput {
            periods_per_year: session.periods_per_year,
            session_id: id.to_string(),
            record,
            research_best_deflated_sharpe_ratio: research
                .best_trial
                .map(|b| b.deflated_sharpe_ratio),
            note: "The holdout is now unsealed and the session is closed: further backtests in \
                   it are refused. Report this result alongside the session's trial count and \
                   deflated Sharpe ratio, whatever it shows."
                .into(),
        })
    }
}
