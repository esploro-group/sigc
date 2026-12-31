//! Model Context Protocol (MCP) server for sigc.
//!
//! Lets an AI assistant (Claude Code, Claude Desktop, Cursor, VS Code, or any
//! MCP client) work with sigc strategies:
//!
//! | Tool | What it does |
//! |------|--------------|
//! | `check_strategy` | Compile a strategy and return structured diagnostics |
//! | `run_backtest` | Compile + backtest on bundled sample data (or the strategy's own data) |
//! | `explain_operator` | Look up an operator, or list them all by category |
//! | `language_reference` | Return the sigc language reference |
//! | `list_examples` | List the bundled strategy library |
//! | `get_example` | Return the source of one example strategy |
//! | `start_session` | Open a research session with a trial ledger and an optional sealed holdout |
//! | `list_sessions` | List the research sessions in the ledger, newest first |
//! | `session_report` | Trial count, Sharpe variance and deflated Sharpe of a session |
//! | `unseal_holdout` | Evaluate one strategy on the sealed holdout, once |
//!
//! Run it with `sigc mcp` (stdio transport).

pub mod core;
mod library_index;
mod prompts;
pub mod reference;
mod resources;
pub mod session;

use std::path::PathBuf;
use std::sync::Arc;

use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        CallToolResult, ContentBlock, GetPromptRequestParams, GetPromptResponse, Implementation,
        ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
        PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ServerCapabilities, ServerConfig,
    },
    schemars,
    service::RequestContext,
    tool, tool_handler, tool_router, ErrorData as McpError, RoleServer, ServerHandler, ServiceExt,
};
use serde::Deserialize;

use crate::core::{Dataset, Workspace};
use crate::session::Ledger;

pub use crate::library_index::STRATEGIES;

const INSTRUCTIONS: &str = "sigc is a compiler and backtester for a small, typed DSL for \
quantitative trading signals (.sig files: data / params / signal / portfolio blocks). \
Workflow: call `language_reference` or `list_examples`/`get_example` to learn the syntax, \
write a strategy, call `check_strategy` until it compiles (look-ahead bias is a compile \
error), then `run_backtest`. For research (searching for a strategy that works), call \
`start_session` first, optionally with a holdout start date, and pass its `session_id` to \
every `run_backtest`: each run is recorded and counted, holdout rows are never shown to \
you, and `session_report` gives the deflated Sharpe ratio across all your trials. Quote \
that, with the trial count, rather than the best raw Sharpe. Call `unseal_holdout` once, \
for your final strategy only; it cannot be repeated. Backtests default to a small bundled \
sample dataset that is only good for exercising the toolchain; report the dataset with any \
numbers you quote, and never present results as investment advice.";

/// Arguments shared by tools that take a strategy.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StrategyArgs {
    /// Strategy source text (.sig syntax). Give this or `path`.
    #[serde(default)]
    pub source: Option<String>,
    /// Path to a .sig file, absolute or relative to the server root. Give this or `source`.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BacktestArgs {
    /// Strategy source text (.sig syntax). Give this or `path`.
    #[serde(default)]
    pub source: Option<String>,
    /// Path to a .sig file, absolute or relative to the server root. Give this or `source`.
    #[serde(default)]
    pub path: Option<String>,
    /// Price panel to use: "sample" (default; bundled 5-ticker daily sample),
    /// "synthetic" (deterministic random walk, 252 bars x 10 assets) or
    /// "declared" (the first file in the strategy's `data:` block, resolved
    /// against the server root).
    #[serde(default)]
    pub dataset: Option<String>,
    /// Annualisation basis. Must agree with the session and strategy when set.
    #[serde(default)]
    pub periods_per_year: Option<u32>,
    /// How many strategy/parameter variants were tried before this one.
    /// Used to deflate the Sharpe ratio for multiple testing. Default 1.
    #[serde(default)]
    pub trials: Option<usize>,
    /// Variance of the per-period Sharpe ratios across those trials. The
    /// deflated Sharpe only deflates when this is > 0. Default 0. Ignored
    /// inside a session, which computes it from its own trials.
    #[serde(default)]
    pub trial_sharpe_variance: Option<f64>,
    /// Research session from `start_session`. The run is recorded as a
    /// trial, holdout rows are excluded, and `trials` and
    /// `trial_sharpe_variance` come from the session's ledger.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Maximum number of long-format weight rows returned (default 0: no rows,
    /// only `weights_total_rows` and `provenance_hash`; capped at 5000).
    /// `weights_truncated` and `weights_total_rows` say when it applied.
    #[serde(default)]
    pub max_weight_rows: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StartSessionArgs {
    /// Positive observations per year. Defaults to 252 at start and inherits at unseal.
    #[serde(default)]
    pub periods_per_year: Option<u32>,
    /// Short label for the session, e.g. "short-term reversal on sample".
    #[serde(default)]
    pub name: Option<String>,
    /// What you expect to find, stated before looking. Recorded in the ledger.
    #[serde(default)]
    pub hypothesis: Option<String>,
    /// First date of the sealed holdout (YYYY-MM-DD). Rows from this date on
    /// are hidden from every backtest in the session until `unseal_holdout`.
    #[serde(default)]
    pub holdout_start: Option<String>,
    /// Last holdout date evaluated by `unseal_holdout` (inclusive). Default:
    /// the end of the data.
    #[serde(default)]
    pub holdout_end: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SessionArgs {
    /// Session id from `start_session`.
    pub session_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UnsealArgs {
    /// Positive observations per year. Defaults to 252 at start and inherits at unseal.
    #[serde(default)]
    pub periods_per_year: Option<u32>,
    /// Session id from `start_session`.
    pub session_id: String,
    /// Final strategy source text (.sig syntax). Give this or `path`.
    #[serde(default)]
    pub source: Option<String>,
    /// Path to the final .sig file. Give this or `source`.
    #[serde(default)]
    pub path: Option<String>,
    /// Dataset, as for run_backtest: "sample" (default) or "declared". It
    /// must have dates.
    #[serde(default)]
    pub dataset: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OperatorArgs {
    /// Operator name, e.g. "zscore" or "rolling_mean". Omit to list all operators.
    #[serde(default)]
    pub name: Option<String>,
    /// When listing, only this category (e.g. "Time-Series", "Cross-Sectional").
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListExamplesArgs {
    /// Only this category: momentum, mean_reversion, multi_factor,
    /// statistical_arbitrage, technical or volatility.
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetExampleArgs {
    /// Example name from `list_examples`, e.g. "cross_sectional_momentum".
    pub name: String,
}

fn json_result<T: serde::Serialize>(value: &T) -> CallToolResult {
    match serde_json::to_string_pretty(value) {
        Ok(s) => CallToolResult::success(vec![ContentBlock::text(s)]),
        Err(e) => CallToolResult::error(vec![ContentBlock::text(e.to_string())]),
    }
}

fn error_result(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

/// Run blocking work on a plain OS thread. The runtime's data loaders create
/// their own Tokio runtimes for S3/HTTP, which is not allowed on a thread
/// that is already inside one (including `spawn_blocking` threads).
async fn off_runtime<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.await.map_err(|_| "worker thread panicked".to_string())
}

/// The sigc MCP server.
#[derive(Clone)]
pub struct SigcMcp {
    workspace: Workspace,
    ledger: Arc<Ledger>,
    tool_router: ToolRouter<SigcMcp>,
}

#[tool_router]
impl SigcMcp {
    /// Create a server that resolves relative paths against `root`. Session
    /// ledgers go to `$SIGC_LEDGER_DIR`, or `<root>/.sigc/ledger`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let ledger_dir = session::default_ledger_dir(&root);
        Self::with_ledger_dir(root, ledger_dir)
    }

    /// Create a server with an explicit ledger directory.
    pub fn with_ledger_dir(root: impl Into<PathBuf>, ledger_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace: Workspace::new(root),
            ledger: Arc::new(Ledger::new(ledger_dir)),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        name = "check_strategy",
        description = "Compile a sigc strategy without running it. Returns ok/diagnostics \
(message, line, column) plus the compiled node count, parameters and declared data sources. \
Look-ahead bias (reading future bars) is reported as a compile error.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn check_strategy(&self, Parameters(args): Parameters<StrategyArgs>) -> CallToolResult {
        let input = match core::strategy_input(args.source, args.path) {
            Ok(i) => i,
            Err(e) => return error_result(e),
        };
        let ws = self.workspace.clone();
        match off_runtime(move || core::check(&ws, &input)).await {
            Ok(Ok(out)) => json_result(&out),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "run_backtest",
        description = "Compile and backtest a sigc strategy, returning total/annualized return, \
Sharpe, max drawdown, turnover, Sortino, Calmar, win rate and a statistical-rigor block \
(probabilistic and deflated Sharpe, permutation p-value). Defaults to the small bundled sample \
dataset; set dataset='declared' to use the strategy's own data file. Every result carries \
provenance (strategy hash, data hash, params). With `session_id`, the run is recorded in the \
session's ledger, holdout rows are excluded, and the deflated Sharpe uses the session's trial \
count. Results describe a historical simulation only.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn run_backtest(&self, Parameters(args): Parameters<BacktestArgs>) -> CallToolResult {
        let input = match core::strategy_input(args.source, args.path) {
            Ok(i) => i,
            Err(e) => return error_result(e),
        };
        let dataset = match Dataset::parse(args.dataset.as_deref()) {
            Ok(d) => d,
            Err(e) => return error_result(e),
        };
        let periods = args.periods_per_year;
        let trials = args.trials.unwrap_or(1);
        let var_sr = args.trial_sharpe_variance.unwrap_or(0.0).max(0.0);
        let ws = self.workspace.clone();
        let ledger = self.ledger.clone();
        let result = match args.session_id {
            Some(id) => {
                off_runtime(move || {
                    ledger.backtest_with_periods(&id, &ws, &input, dataset, trials, periods)
                })
                .await
            }
            None => {
                off_runtime(move || {
                    core::backtest_requested(&ws, &input, dataset, trials, var_sr, periods)
                })
                .await
            }
        };
        match result {
            Ok(Ok(out)) => json_result(&core::cap_weight_rows(
                out,
                args.max_weight_rows.unwrap_or(0).min(5000),
            )),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "start_session",
        description = "Open a research session before searching for a strategy. Returns a \
session_id to pass to run_backtest: every backtest in the session is recorded in an \
append-only ledger (params, strategy hash, data fingerprint, metrics) and counted, so \
session_report can deflate the best Sharpe ratio by the number of trials actually run. \
Optionally seal a holdout: rows from holdout_start on are hidden from every backtest in the \
session until unseal_holdout.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn start_session(
        &self,
        Parameters(args): Parameters<StartSessionArgs>,
    ) -> CallToolResult {
        let ledger = self.ledger.clone();
        match off_runtime(move || {
            ledger.start_with_periods(
                args.name,
                args.hypothesis,
                args.holdout_start,
                args.holdout_end,
                args.periods_per_year,
            )
        })
        .await
        {
            Ok(Ok(out)) => json_result(&out),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "list_sessions",
        description = "List the research sessions in the ledger, newest first: id, name, \
hypothesis, start time, trial count and holdout state (none, sealed or unsealed). Use it to \
find a session to continue or report after a restart. Ledger files that cannot be read are \
listed under skipped.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_sessions(&self) -> CallToolResult {
        let ledger = self.ledger.clone();
        match off_runtime(move || ledger.list()).await {
            Ok(Ok(out)) => json_result(&out),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "session_report",
        description = "Summarise a research session: number of trials, distinct strategies, \
variance of the trials' Sharpe ratios, the Sharpe expected from luck alone, and the best \
trial's probabilistic and deflated Sharpe ratios (deflated by this session's trial count). \
Also shows whether the holdout is sealed and, once unsealed, its result, and ledger_head: the \
hash of the ledger's last line, which commits to every trial; quote it with the result. A ledger \
whose hash chain is broken (a line edited, inserted, deleted or moved) is refused.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn session_report(&self, Parameters(args): Parameters<SessionArgs>) -> CallToolResult {
        let ledger = self.ledger.clone();
        match off_runtime(move || ledger.report(&args.session_id)).await {
            Ok(Ok(out)) => json_result(&out),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "unseal_holdout",
        description = "Evaluate one final strategy on the session's sealed holdout. This can \
be done once per session and cannot be undone: the result is recorded in the ledger and the \
session is closed to further backtests. Call it only when research is finished, and report \
the result whatever it is.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn unseal_holdout(&self, Parameters(args): Parameters<UnsealArgs>) -> CallToolResult {
        let input = match core::strategy_input(args.source, args.path) {
            Ok(i) => i,
            Err(e) => return error_result(e),
        };
        let dataset = match Dataset::parse(args.dataset.as_deref()) {
            Ok(d) => d,
            Err(e) => return error_result(e),
        };
        let ws = self.workspace.clone();
        let ledger = self.ledger.clone();
        match off_runtime(move || {
            ledger.unseal_with_periods(
                &args.session_id,
                &ws,
                &input,
                dataset,
                args.periods_per_year,
            )
        })
        .await
        {
            Ok(Ok(out)) => json_result(&out),
            Ok(Err(e)) | Err(e) => error_result(e),
        }
    }

    #[tool(
        name = "explain_operator",
        description = "Look up a sigc operator (syntax, description, example, category). \
Without `name`, list every documented operator grouped by category.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn explain_operator(&self, Parameters(args): Parameters<OperatorArgs>) -> CallToolResult {
        match args.name {
            Some(name) => match core::explain_operator(&name) {
                Ok(ops) => json_result(&ops),
                Err(e) => error_result(e),
            },
            None => json_result(&core::list_operators(args.category.as_deref())),
        }
    }

    #[tool(
        name = "language_reference",
        description = "Return the sigc language reference (program structure, data/params/signal/\
portfolio blocks, macros, functions, operators) as Markdown.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn language_reference(&self) -> CallToolResult {
        CallToolResult::success(vec![ContentBlock::text(core::LANGUAGE_REFERENCE)])
    }

    #[tool(
        name = "list_examples",
        description = "List the bundled strategy library (name, category, one-line description). \
Fetch a full source with get_example.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_examples(
        &self,
        Parameters(args): Parameters<ListExamplesArgs>,
    ) -> CallToolResult {
        json_result(&core::list_examples(args.category.as_deref()))
    }

    #[tool(
        name = "get_example",
        description = "Return the .sig source of one example strategy from list_examples.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_example(&self, Parameters(args): Parameters<GetExampleArgs>) -> CallToolResult {
        match core::get_example(&args.name) {
            Ok((category, name, src)) => CallToolResult::success(vec![ContentBlock::text(
                format!("// strategies/{category}/{name}.sig\n{src}"),
            )]),
            Err(e) => error_result(e),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SigcMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        )
        .with_server_info(
            Implementation::new("sigc", env!("CARGO_PKG_VERSION"))
                .with_title("sigc: the quant's compiler")
                .with_website_url("https://sigc.esploro.group"),
        )
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(prompts::list()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        prompts::get(&request).map(Into::into)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let ledger = self.ledger.clone();
        off_runtime(move || resources::list(&ledger))
            .await
            .map_err(|e| McpError::internal_error(e, None))?
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(resources::list_templates())
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let ledger = self.ledger.clone();
        let uri = request.uri;
        off_runtime(move || resources::read(&ledger, &uri))
            .await
            .map_err(|e| McpError::internal_error(e, None))?
            .map(Into::into)
    }
}

/// Serve over stdio until the client disconnects. Session ledgers go to
/// `ledger_dir`, or the default (see `SigcMcp::new`).
pub async fn serve_stdio(root: PathBuf, ledger_dir: Option<PathBuf>) -> anyhow::Result<()> {
    let server = match ledger_dir {
        Some(dir) => SigcMcp::with_ledger_dir(root, dir),
        None => SigcMcp::new(root),
    };
    let service = server.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
