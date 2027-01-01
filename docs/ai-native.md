# sigc for AI agents: honest quantitative research

sigc is becoming the place where an AI agent does quantitative research honestly. This document
says what that means, what works today, and what is planned. Every planned item is an issue on the
[roadmap board](https://github.com/orgs/esploro-group/projects/1) with the
[`ai-native`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aai-native) label.

## The problem

An agent with a backtester is a very fast strategy search. It can write, run and discard a hundred
variants in an hour, and then report the best one. The best of a hundred backtests looks good even
when none of the variants has any skill: that is selection bias, and it is the usual way backtests
mislead. A person doing the same search forgets most of the variants they tried. An agent forgets
all of them when its context ends.

The statistics to correct for this exist. The deflated Sharpe ratio (DSR; Bailey and López de
Prado, 2014) asks whether the best Sharpe ratio beats the best one you would expect from that many
unskilled trials. It needs two numbers: how many trials were run, and how much their Sharpe ratios
varied. Those numbers are only honest if the tool records them, not if the researcher reports them.

## Principles

1. **Count everything.** Every backtest in a research session is recorded and counted. The deflated
   Sharpe ratio uses the count the tool kept, not a number someone types in.
2. **Seal what you test on.** A holdout declared at the start of a session is invisible to research
   runs and can be evaluated once.
3. **Record what produced every number.** Every result carries its provenance: a hash of the
   strategy source, the resolved parameters, a hash of the data and the versions involved.
4. **Refuse rather than degrade.** When sigc cannot do what a program says, it fails with an
   error that says why. It does not substitute data, defaults or a different signal.
5. **Machine-readable first.** Agents read JSON, not coloured tables. Every interface an agent uses
   has a documented structured form.

## What works today

| Piece | Where |
|---|---|
| Look-ahead bias is a compile error: every node tracks how far it reads into the future, and a signal that reads any future bar does not compile | `crates/sig_compiler` (`peek`), `examples/leaky/` |
| A program means what it says: operator settings bind by position, keyword and `params` name ([#1](https://github.com/esploro-group/sigc/issues/1)), literals and unary minus run ([#2](https://github.com/esploro-group/sigc/issues/2)), the `portfolio` block chooses the traded signal, the long/short fractions and the date range, and unsupported portfolio features are errors ([#3](https://github.com/esploro-group/sigc/issues/3)) | `crates/sig_compiler`, `crates/sig_runtime` |
| A missing data file is an error, never a silent synthetic backtest; synthetic data is labelled and only used on request ([#9](https://github.com/esploro-group/sigc/issues/9)) | `sigc run --synthetic` |
| Rigor statistics: PSR, DSR, Bonferroni haircut, Holm and BHY adjustments, sign-flip permutation test, minimum track record length, PBO | `crates/sig_runtime/src/rigor.rs` |
| An MCP server, so an agent can check, explain and backtest strategies without a shell | `sigc mcp`, `crates/sig_mcp` |
| **Research sessions**: a trial ledger, session-level deflation and a sealed holdout | `start_session`, `run_backtest(session_id)`, `list_sessions`, `session_report`, `unseal_holdout` in `crates/sig_mcp/src/session.rs` |
| Provenance on every MCP backtest result | `provenance` in the `run_backtest` output |
| Agent-facing docs | [`llms.txt`](../llms.txt), the README's [For AI agents](../README.md#for-ai-agents) section, the MCP server's instructions |
| A Claude Code and Codex plugin: the MCP server plus skills for research, writing `.sig` and reviewing results | `.claude-plugin/`, `.mcp.json`, `skills/`; [setup](../documentation/docs/integrations/agent-harnesses.md) |

The backtester evaluates signals on a dates x assets panel: cross-sectional operators work across
the assets of each date ([#4](https://github.com/esploro-group/sigc/issues/4)), results do not
depend on column order ([#5](https://github.com/esploro-group/sigc/issues/5)), and a test checks
that changing later data never changes an earlier signal. Research sessions record and deflate
what the backtester computes; the panel model is what makes that worth recording.

## Research sessions

### The workflow

```text
start_session(name, hypothesis, holdout_start="2024-04-01")  -> session_id
  check_strategy(...)                                         (not counted)
  run_backtest(source, session_id)                            trial 1
  run_backtest(source', session_id)                           trial 2
  ...
session_report(session_id)          -> trials, Sharpe variance, best trial's PSR and DSR
unseal_holdout(session_id, final)   -> the final strategy on the holdout, once
```

The MCP server's instructions describe this workflow to the agent, so a client that reads them
does not need a custom prompt.

### What is a trial

A trial is a `run_backtest` call with a `session_id` that produced a result. Compiling
(`check_strategy`) is not a trial: it does not look at returns. A run refused because it would
touch the holdout is not a trial: it saw nothing. Runs outside any session are not counted
anywhere; the point of a session is that the agent opts in at the start, before it has seen a
result, and the ledger then counts everything that follows.

### The ledger

Each session is one append-only [JSON Lines](https://jsonlines.org) file,
`<ledger-dir>/<session_id>.jsonl`. The directory is `sigc mcp --ledger-dir`, else
`$SIGC_LEDGER_DIR`, else `<root>/.sigc/ledger`. The file is the session's only state: there is no
database and no in-memory cache, so a session survives a server restart and can be committed next
to the strategy it produced. Each line is one event:

| Event | Fields |
|---|---|
| `session_started` | `session_id`, `started_at_unix`, `sigc_version`, `name`, `hypothesis`, `holdout` (`start`, optional `end`) |
| `trial` | `trial` (1-based), `at_unix`, `file`, `provenance`, `periods`, `holdout_rows_excluded`, `metrics`, `stats` (per-period `n`, `mean`, `std`, `skew`, `kurt`, `sharpe`) |
| `holdout_unsealed` | `at_unix`, `file`, `provenance`, `trials_before_unseal`, `matches_trial`, `holdout`, `result` (holdout-only metrics) |

`provenance` is the same block every `run_backtest` result carries:

| Field | Meaning |
|---|---|
| `sigc_version`, `ir_format_version` | The compiler and its lowering rules |
| `strategy_hash` | blake3 of the strategy source text |
| `params` | The resolved `params:` values |
| `dataset` | `sample`, `synthetic` or `declared` |
| `data.blake3`, `data.method` | blake3 of the data file's bytes (`file`), or of the panel's column names and values when there is no local file (`content`) |
| `start_date`, `end_date` | The date range applied to the data |

### The hash chain

Every line also carries `prev`: the blake3 hash, as lowercase hex, of the exact bytes of the line
before it, without its trailing newline. The first line's `prev` is the hash of the empty string
(`af1349b9…3262`). `prev` is always the first key:

```json
{"prev":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","event":"session_started",...}
{"prev":"<blake3 of line 1>","event":"trial","trial":1,...}
```

The hash covers the bytes as written, so checking a ledger never re-serialises it, and any change
to a line, even whitespace or the last digit of a float, changes its hash. A committed fixture
(`crates/sig_mcp/tests/fixtures/`) pins the format.

Every load (`run_backtest`, `session_report`, `list_sessions`, `unseal_holdout`) verifies the chain
first and never writes while doing so. A broken chain is an error that names the first bad line;
the session is refused, and `list_sessions` lists it under `skipped`. `session_report` returns
`ledger_chain` (`chained` or `unchained`) and `ledger_head`, the hash of the last line. Because each
line commits to the one before it, the head commits to the whole ledger: quote it next to a result
("session s…, 37 trials, head 5593aac3").

What the chain detects, and what it does not:

| Change to the file | Detected |
|---|---|
| Editing any line except the last | Yes |
| Deleting a line, including the first | Yes |
| Inserting a line, or moving one | Yes |
| Mixing lines with and without `prev` | Yes |
| Cutting lines off the end | Only against a head quoted or stored elsewhere |
| Editing the last line | Only against a head quoted or stored elsewhere |
| Rewriting the whole file with a fresh, valid chain | Only against a head quoted or stored elsewhere |

A chain makes a ledger tamper-evident relative to its head, nothing more. Anchoring the head (in a
git commit, a signature, or a message to the person you report to) is what turns it into a
commitment; built-in anchoring is a possible follow-up.

Ledgers written before the chain existed have no `prev` on any line. They still load, are reported
as `ledger_chain: "unchained"` with no `ledger_head`, and lines appended to them stay unchained, so
a file never mixes the two forms. Edits to an unchained ledger cannot be detected; start a new
session to get a chained one.

### Deflation

`session_report` takes the per-period Sharpe ratio of every trial, their sample variance `V` and
their count `N`, and computes the Sharpe ratio that the best of `N` unskilled trials would reach by
chance:

```text
SR* = sqrt(V) * ( (1 - γ) Φ⁻¹(1 - 1/N) + γ Φ⁻¹(1 - 1/(N e)) ),   γ ≈ 0.5772
```

The deflated Sharpe ratio of the best trial is its probabilistic Sharpe ratio against `SR*`,
allowing for the skewness and kurtosis of its returns. Inside a session, `run_backtest`'s own rigor
block uses the session's count so far and the same variance, so every intermediate result is
already deflated. The `trials` argument can raise the count (for trials run elsewhere) but never
lower it.

The DSR assumes the trials are independent. A 20-day and a 21-day lookback are not, so the raw
count overstates the multiple-testing burden. Each recorded trial stores a compact fixed-length
sketch of its per-period return series (`return_sketch`, bucket-averaged down to at most 256
observations). When every trial in a session has a sketch with at least 2 observations,
`session_report` computes the eigenvalue participation ratio of the `m × m` Pearson correlation
matrix `R`:

```text
N_eff = (Σ λᵢ)² / Σ λᵢ² = m² / ||R||_F² = m² / Σᵢⱼ ρᵢⱼ²
```

`N_eff` is bounded in `[1, m]` (equals `1` for identical/perfectly correlated trials and approaches
`m` for independent signals). `session_report` reports `trials` (raw) alongside `effective_trials`,
`deflated_trial_count_basis` (`"effective"` or `"raw"`), `deflated_trial_count_reason`,
`expected_max_sharpe_per_period`, `expected_max_sharpe_per_period_raw`,
`best_trial.deflated_sharpe_ratio`, and `best_trial.deflated_sharpe_ratio_raw`.

Assumptions and limits:
- `effective_num_trials` uses linear Pearson correlation over the common prefix of the return
  sketches; non-linear dependence and tail co-movement are not captured.
- Finite-sample noise in independent series slightly lowers `N_eff` below `m` (e.g. `~9.6` for
  10 independent trials over 256 periods).
- The Gumbel `expected_max_sharpe_eff` approximation is clamped at `0.0` just above `N_eff = 1.0`.
- Sharpe variance `V` is still taken across all recorded trials rather than cluster representatives.
- Older ledgers without `return_sketch` fall back to the raw trial count (`"raw"`).

Each trial also appends its date-aligned per-period return series to a sidecar file
(`<session_id>.returns.jsonl`) beside the ledger so the main ledger stays compact.
`session_report` groups comparable trials by `(provenance.data.blake3, start_date, end_date)`,
aligns dated returns on their common dates, picks the largest group, and computes Combinatorially
Symmetric Cross-Validation Probability of Backtest Overfitting (`pbo_cscv`) with the largest even
split count in `[10, 8, 6, 4, 2]` giving at least two observations per split. `session_report.pbo`
reports `probability`, `trials_used`, `splits_used`, `combinations`, `periods_used`, and
`unavailable_reason` (populated for fewer than two comparable trials, legacy ledgers without the
sidecar, or too few aligned observations). Malformed or truncated sidecar lines are skipped so
`session_report` (including DSR and holdout state) still succeeds, and the affected trial is
treated as not comparable with the bad line number(s) noted in `unavailable_reason`.

The broader research question remains [#14](https://github.com/esploro-group/sigc/issues/14).

### The sealed holdout

`start_session(holdout_start="YYYY-MM-DD")` seals every row dated on or after `holdout_start`.
Inside the session:

- A strategy without a `backtest from .. to ..` range runs on the rows before the holdout. The
  holdout rows are cut from the panel before the signal is computed, so they cannot leak in through
  a rolling window or a normalisation. The result reports how many rows were excluded.
- A strategy whose range reaches into the holdout is refused, with an error that says how to fix
  it, and the refusal is not counted.
- A dataset without ISO dates (the synthetic panel) cannot enforce a holdout, so it is refused.

`unseal_holdout(session_id, final strategy)` evaluates one strategy on the holdout rows. The rows
before the holdout warm the signal up; only holdout rows are scored. It can be called once: the
result is appended to the ledger, together with the number of trials run before it and the trial
that used the same source, and the session is closed to further backtests. If the data has no
holdout rows, nothing is evaluated and the holdout stays sealed.

### What a session does not stop

A session is a record, not a sandbox. An agent can run backtests outside a session, start a new
session to get a fresh count, or edit the ledger file. sigc makes these visible rather than
impossible: sessions are listed ([#87](https://github.com/esploro-group/sigc/issues/87)), every
result outside a session says it was not counted, and the ledger is hash-chained
([#85](https://github.com/esploro-group/sigc/issues/85)), so edits, insertions and deletions are
detected and `session_report` gives a head hash to quote; cutting trials off the end shows only
against a head recorded elsewhere. When you
read a result an agent reports, ask for the session id and read the report yourself.

## Agent-facing documentation

- [`llms.txt`](../llms.txt) at the repository root follows the [llms.txt](https://llmstxt.org)
  convention: what sigc is, the rules an agent must follow, and links to the reference material.
- The README's [For AI agents](../README.md#for-ai-agents) section is the short agent guide: the
  research workflow, what to quote, and what not to claim.
- The MCP server's `instructions` carry the same workflow to any MCP client.
- The skills in [`skills/`](../skills/) (`sigc-research`, `sigc-write`, `sigc-review`) carry it to
  Claude Code and Codex, through the plugin in [`.claude-plugin/`](../.claude-plugin/). Setup for
  each harness is in [Coding agents](../documentation/docs/integrations/agent-harnesses.md).
- [`AGENTS.md`](../AGENTS.md) is for agents that work *on* sigc (build, test, conventions), not for
  agents that use it for research.

## Roadmap

### Structured output everywhere

Agents with a shell should not scrape coloured text.

| Issue | |
|---|---|
| [#80](https://github.com/esploro-group/sigc/issues/80) | `--json` on every CLI command, with documented schemas shared with the MCP server |
| [#86](https://github.com/esploro-group/sigc/issues/86) | `sigc compile --json` (good first issue) |
| [#27](https://github.com/esploro-group/sigc/issues/27) | Provenance in every CLI and Python report |
| [#23](https://github.com/esploro-group/sigc/issues/23), [#24](https://github.com/esploro-group/sigc/issues/24), [#19](https://github.com/esploro-group/sigc/issues/19) | Output flags that silently do nothing; a CLI reference that matches `--help` |

### Sessions beyond MCP, and stronger statistics

| Issue | |
|---|---|
| [#77](https://github.com/esploro-group/sigc/issues/77) | `sigc session`: the same sessions from the CLI, sharing the ledger |
| [#78](https://github.com/esploro-group/sigc/issues/78) | Deflate by the effective number of correlated trials (implemented via participation ratio over return sketches) |
| [#79](https://github.com/esploro-group/sigc/issues/79) | Probability of backtest overfitting across a session's trials |
| [#30](https://github.com/esploro-group/sigc/issues/30) | Parameter sweeps and walk-forward runs that count their own trials |
| [#14](https://github.com/esploro-group/sigc/issues/14) | Research: how should an interactive search count trials? |
| [#12](https://github.com/esploro-group/sigc/issues/12) | Domain review of the rigor statistics |

### Provenance you can check

| Issue | |
|---|---|
| [#84](https://github.com/esploro-group/sigc/issues/84) | `sigc reproduce`: rerun a result from its provenance and say which input changed |
| [#85](https://github.com/esploro-group/sigc/issues/85) | Hash-chain the session ledger so edits and deletions are detectable (done: see [The hash chain](#the-hash-chain)) |
| [#52](https://github.com/esploro-group/sigc/issues/52) | Tamper-evident audit log for the CLI, daemon and MCP server |

### MCP resources and prompts

| Issue | |
|---|---|
| [#81](https://github.com/esploro-group/sigc/issues/81) | Resources: the language reference, operators, examples, the agent guide and session ledgers |
| [#82](https://github.com/esploro-group/sigc/issues/82) | Prompts: `research_strategy`, `review_strategy`, `explain_result` |
| [#87](https://github.com/esploro-group/sigc/issues/87) | A read-only `list_sessions` tool (good first issue) |
| [#88](https://github.com/esploro-group/sigc/issues/88) | Example: a full research session over MCP from Python (good first issue) |

### Evaluating agents

The claim that sigc makes agent research honest is testable, and should be tested in public.

| Issue | |
|---|---|
| [#83](https://github.com/esploro-group/sigc/issues/83) | Benchmark: can an agent find a planted signal without overfitting, and report nothing on a null panel? |
| [#15](https://github.com/esploro-group/sigc/issues/15) | Research: invariances a signal's output should satisfy |
| [#13](https://github.com/esploro-group/sigc/issues/13) | Research: type discipline that rules out look-ahead bias |

## Contributing

Pick an issue with the `ai-native` label and comment to claim it. The three good first issues
(#86, #87, #88) each touch one or two files. For anything that changes what a session counts or
how deflation is computed, start a thread in
[Discussions](https://github.com/esploro-group/sigc/discussions/categories/ideas) first: those
choices decide what the numbers mean. See [CONTRIBUTING.md](../CONTRIBUTING.md) for the PR flow.

## References

- D. H. Bailey and M. López de Prado, "The Deflated Sharpe Ratio: Correcting for Selection Bias,
  Backtest Overfitting and Non-Normality", *Journal of Portfolio Management* 40(5), 2014.
- D. H. Bailey, J. M. Borwein, M. López de Prado and Q. J. Zhu, "The Probability of Backtest
  Overfitting", *Journal of Computational Finance* 20(4), 2017.
- C. R. Harvey, Y. Liu and H. Zhu, "... and the Cross-Section of Expected Returns", *Review of
  Financial Studies* 29(1), 2016.
