# sigc roadmap

sigc is pre-release. This file explains where the project is going and in what order. The live
version is the set of GitHub milestones and the
[roadmap board](https://github.com/orgs/esploro-group/projects/1); every item below is an issue there,
and this file is updated when milestones change.

Items labelled [`roadmap`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aroadmap)
are larger pieces of work that one person can own end to end. Each one names the modules it touches,
says when it is done, and lists the design questions to settle (in the issue or in
[Discussions](https://github.com/esploro-group/sigc/discussions/categories/ideas)) before coding.
Comment on an issue to claim it; [CONTRIBUTING.md](../CONTRIBUTING.md) has the details.

## 0.2: results you can trust

[Milestone](https://github.com/esploro-group/sigc/milestone/1)

The panel execution model ([#4](https://github.com/esploro-group/sigc/issues/4), [#5](https://github.com/esploro-group/sigc/issues/5)), the `portfolio` block ([#3](https://github.com/esploro-group/sigc/issues/3)), argument binding
([#1](https://github.com/esploro-group/sigc/issues/1), [#2](https://github.com/esploro-group/sigc/issues/2)) and the data-loading fix ([#9](https://github.com/esploro-group/sigc/issues/9)) have landed; 0.2 still needs macros, provenance and the first release.

| Area | Issues |
|---|---|
| Arguments, literals and macros bind as written | [#1](https://github.com/esploro-group/sigc/issues/1), [#2](https://github.com/esploro-group/sigc/issues/2), [#26](https://github.com/esploro-group/sigc/issues/26) |
| The `portfolio` block is honoured | [#3](https://github.com/esploro-group/sigc/issues/3) |
| A panel execution model: cross-sectional operators across assets, no look-ahead, no dependence on column order | [#4](https://github.com/esploro-group/sigc/issues/4), [#5](https://github.com/esploro-group/sigc/issues/5) |
| The CLI fails instead of substituting data; the deflated Sharpe ratio is deflated | [#9](https://github.com/esploro-group/sigc/issues/9), [#11](https://github.com/esploro-group/sigc/issues/11) |
| Every report records the sigc version, semantics version, IR hash and data hash | [#27](https://github.com/esploro-group/sigc/issues/27) |
| A first release: GitHub binaries, `install.sh`, crates.io, a VS Code package that activates | [#6](https://github.com/esploro-group/sigc/issues/6), [#7](https://github.com/esploro-group/sigc/issues/7), [#8](https://github.com/esploro-group/sigc/issues/8) |
| Review of the rigor statistics; CLI reference | [#12](https://github.com/esploro-group/sigc/issues/12), [#19](https://github.com/esploro-group/sigc/issues/19) |

How these fixes change existing results, and how arguments should bind, is being settled in the
[RFC](https://github.com/esploro-group/sigc/discussions/16).

## 0.3: a research workflow

[Milestone](https://github.com/esploro-group/sigc/milestone/2)

Once results are trustworthy, make sigc useful for day-to-day signal research. Most items build on
the panel model from [#4](https://github.com/esploro-group/sigc/issues/4).

| Item | Size |
|---|---|
| [#28](https://github.com/esploro-group/sigc/issues/28) Point-in-time fundamentals and sector data: as-of alignment and `neutralize(x, by=group)` | L |
| [#29](https://github.com/esploro-group/sigc/issues/29) Transaction costs and capacity: use the existing `CostModel`; report gross, net and break-even cost | L |
| [#30](https://github.com/esploro-group/sigc/issues/30) Parameter sweeps and walk-forward evaluation that count their own trials for the DSR and PBO | L |
| [#31](https://github.com/esploro-group/sigc/issues/31) Signal diagnostics: information coefficient, IC decay, quantile returns | M |
| [#32](https://github.com/esploro-group/sigc/issues/32) pysigc: backtest pandas and Polars DataFrames directly; wheels built in CI | M |
| [#33](https://github.com/esploro-group/sigc/issues/33) `sigc fmt` and formatting, rename and references in `sigc-lsp` | M |

## AI-native research

[docs/ai-native.md](ai-native.md) describes the direction: an agent that researches strategies
with sigc has every backtest counted, overfitting measured from that count, a holdout it cannot
peek at, and provenance on every result. Research sessions in the MCP server are the first piece;
the rest is tracked under the
[`ai-native`](https://github.com/esploro-group/sigc/issues?q=is%3Aopen+label%3Aai-native) label
([#77](https://github.com/esploro-group/sigc/issues/77) to
[#88](https://github.com/esploro-group/sigc/issues/88)).

## Later: point-in-time universes and scale

[Milestone](https://github.com/esploro-group/sigc/milestone/3)

| Item | Size |
|---|---|
| [#34](https://github.com/esploro-group/sigc/issues/34) Point-in-time universes: membership by date, missing means missing, delisting returns | L |
| [#35](https://github.com/esploro-group/sigc/issues/35) Performance budget at realistic scale: end-to-end panel benchmarks and linear-time kernels | L |

The open research questions feed into this milestone and may add items to it:
look-ahead types ([#13](https://github.com/esploro-group/sigc/issues/13)), counting trials for the
deflated Sharpe ratio ([#14](https://github.com/esploro-group/sigc/issues/14)) and invariances a
signal should satisfy ([#15](https://github.com/esploro-group/sigc/issues/15)). They are collected in
[Discussions](https://github.com/esploro-group/sigc/discussions/17).

## Not planned for now

An earlier version of this file listed live trading, broker integrations, order management, alerting,
scheduling and regulatory reporting. `crates/sig_runtime` contains library code for some of these
(`alerts.rs`, `scheduler.rs`, `result_store.rs`, `connectors.rs`), but none of it is on the path that
`sigc run` takes, and none of it is planned until backtests are trustworthy. If you need one of them,
open an Ideas discussion with the use case.

## Proposing a change

Open an issue for a bug or a small feature. For anything that changes the language or the meaning
of results, start an [Ideas discussion](https://github.com/esploro-group/sigc/discussions/categories/ideas)
first, in the shape of the [argument-binding RFC](https://github.com/esploro-group/sigc/discussions/16):
background, the question, options with trade-offs, and a leaning.
