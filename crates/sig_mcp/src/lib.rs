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
//!
//! Run it with `sigc mcp` (stdio transport).

pub mod core;
mod library_index;
pub mod reference;

use std::path::PathBuf;

use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt,
};
use serde::Deserialize;

use crate::core::{Dataset, Workspace};

pub use crate::library_index::STRATEGIES;

const INSTRUCTIONS: &str = "sigc is a compiler and backtester for a small, typed DSL for \
quantitative trading signals (.sig files: data / params / signal / portfolio blocks). \
Workflow: call `language_reference` or `list_examples`/`get_example` to learn the syntax, \
write a strategy, call `check_strategy` until it compiles (look-ahead bias is a compile \
error), then `run_backtest`. Backtests default to a small bundled sample dataset that is \
only good for exercising the toolchain; report the dataset with any numbers you quote, \
and never present results as investment advice.";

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
    /// How many strategy/parameter variants were tried before this one.
    /// Used to deflate the Sharpe ratio for multiple testing. Default 1.
    #[serde(default)]
    pub trials: Option<usize>,
    /// Variance of the per-period Sharpe ratios across those trials. The
    /// deflated Sharpe only deflates when this is > 0. Default 0.
    #[serde(default)]
    pub trial_sharpe_variance: Option<f64>,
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
    tool_router: ToolRouter<SigcMcp>,
}

#[tool_router]
impl SigcMcp {
    /// Create a server that resolves relative paths against `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            workspace: Workspace::new(root),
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
dataset; set dataset='declared' to use the strategy's own data file. Results describe a \
historical simulation only.",
        annotations(read_only_hint = true, open_world_hint = false)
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
        let trials = args.trials.unwrap_or(1);
        let var_sr = args.trial_sharpe_variance.unwrap_or(0.0).max(0.0);
        let ws = self.workspace.clone();
        match off_runtime(move || core::backtest(&ws, &input, dataset, trials, var_sr)).await {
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
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("sigc", env!("CARGO_PKG_VERSION"))
                    .with_title("sigc: the quant's compiler")
                    .with_website_url("https://sigc.esploro.group"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

/// Serve over stdio until the client disconnects.
pub async fn serve_stdio(root: PathBuf) -> anyhow::Result<()> {
    let service = SigcMcp::new(root).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
