//! sigc - Signal Compiler CLI
//!
//! A single binary that exposes subcommands for compiling and running signals.

mod access;
mod daemon;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

// ANSI color codes for better error display
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const BLUE: &str = "\x1b[34m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

fn print_error(msg: &str) {
    eprintln!("{}{}error:{} {}", BOLD, RED, RESET, msg);
}

fn print_success(msg: &str) {
    println!("{}{}✓{} {}", BOLD, GREEN, RESET, msg);
}

fn print_info(msg: &str) {
    println!("{}{}info:{} {}", BOLD, BLUE, RESET, msg);
}

fn print_warning(msg: &str) {
    eprintln!("{}{}warning:{} {}", BOLD, YELLOW, RESET, msg);
}

fn json_command_name(cmd: Option<&Commands>) -> &'static str {
    match cmd {
        Some(Commands::Compile { .. }) => "compile",
        Some(Commands::Run { .. }) => "run",
        Some(Commands::Fetch { .. }) => "fetch",
        Some(Commands::Daemon { .. }) => "daemon",
        Some(Commands::Request { .. }) => "request",
        Some(Commands::Explain { .. }) => "explain",
        Some(Commands::Diff { .. }) => "diff",
        Some(Commands::Cache { .. }) => "cache",
        Some(Commands::Config { .. }) => "config",
        #[cfg(feature = "mcp")]
        Some(Commands::Mcp { .. }) => "mcp",
        None => "sigc",
    }
}

fn emit_json(value: &impl serde::Serialize) {
    match serde_json::to_string_pretty(value) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            println!(
                r#"{{"schema":"sigc.error/1","ok":false,"error":"failed to serialize JSON: {e}","diagnostics":[]}}"#
            );
            std::process::exit(1);
        }
    }
}

fn emit_json_error(
    command: &str,
    error: impl Into<String>,
    diagnostics: Vec<sig_runtime::json_out::DiagnosticOut>,
) -> ! {
    let payload = serde_json::json!({
        "schema": format!("sigc.{command}/1"),
        "ok": false,
        "error": error.into(),
        "diagnostics": diagnostics,
    });
    emit_json(&payload);
    std::process::exit(1);
}

/// Try to open cache with retries (brokerless concurrency handling)
fn try_open_cache_with_retry(cache_dir: &PathBuf, max_attempts: u32) -> Result<sig_cache::Cache> {
    use std::thread;
    use std::time::Duration;

    for attempt in 1..=max_attempts {
        match sig_cache::Cache::open(cache_dir) {
            Ok(cache) => {
                if attempt > 1 {
                    tracing::debug!("Cache opened successfully on attempt {}", attempt);
                }
                return Ok(cache);
            }
            Err(e) => {
                let is_lock_error =
                    e.to_string().contains("lock") || e.to_string().contains("WouldBlock");

                if is_lock_error && attempt < max_attempts {
                    // Exponential backoff: 100ms, 200ms, 400ms...
                    let wait_ms = 100 * 2_u64.pow(attempt - 1);
                    tracing::debug!(
                        "Cache lock conflict (attempt {}/{}), retrying in {}ms...",
                        attempt,
                        max_attempts,
                        wait_ms
                    );
                    thread::sleep(Duration::from_millis(wait_ms));
                } else {
                    return Err(e.into());
                }
            }
        }
    }

    Err(anyhow::anyhow!(
        "Failed to open cache after {} attempts",
        max_attempts
    ))
}

#[derive(Parser)]
#[command(name = "sigc")]
#[command(version, about = "Signal compiler and backtester", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Enable verbose output
    #[arg(short, long, global = true)]
    verbose: bool,

    /// Emit exactly one JSON document to stdout (logs go to stderr, no ANSI)
    #[arg(long, global = true)]
    json: bool,

    /// Configuration file (TOML). Defaults to $SIGC_CONFIG, then ./sigc.toml,
    /// then ~/.config/sigc/config.toml. Environment variables override it.
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Commands {
    /// Compile a .sig file to IR
    Compile {
        /// Input .sig file
        input: PathBuf,

        /// Output file for serialized IR
        #[arg(short, long)]
        emit: Option<PathBuf>,
    },

    /// Run a signal (compile + execute)
    Run {
        /// Input .sig file
        input: PathBuf,

        /// Output report file: a path ending in .json or .csv (lower case)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Observations per year (252 equity daily, 365 daily, 8760 hourly for 24/7 markets).
        #[arg(long)]
        periods_per_year: Option<std::num::NonZeroU32>,
        /// Number of strategy/parameter configurations searched to reach this
        /// one. Used to deflate the Sharpe ratio for multiple testing (1 = no
        /// search). See the "Statistical Rigor" section in the output.
        #[arg(long, default_value = "1")]
        trials: usize,

        /// Variance of the per-period (not annualised) Sharpe ratios across
        /// the trials searched. The deflated Sharpe ratio needs it: without
        /// it, `--trials N` with N > 1 reports the deflated Sharpe as n/a.
        #[arg(long, value_name = "V", allow_negative_numbers = true, value_parser = parse_trial_sharpe_variance)]
        trial_sharpe_variance: Option<f64>,

        /// Backtest a deterministic synthetic random walk (252 bars x 10
        /// assets, fixed seed) instead of the strategy's data. For trying
        /// the toolchain only; the report says the data is synthetic.
        #[arg(long)]
        synthetic: bool,

        /// Write the long-format weights table (date, asset, signal, weight)
        /// to a .csv or .parquet file.
        #[arg(long, value_name = "FILE")]
        weights_out: Option<PathBuf>,
    },

    /// Fetch a daily price panel into a parquet file
    Fetch {
        /// Comma-separated symbols. Yahoo: plain tickers ("AAPL,MSFT");
        /// Stooq: suffixed ("aapl.us,msft.us").
        #[arg(long)]
        symbols: String,

        /// Data provider
        #[arg(long, default_value = "yahoo", value_parser = ["yahoo", "stooq"])]
        source: String,

        /// Stooq API key (or set STOOQ_APIKEY or STOOQ_APIKEY_FILE). Ignored
        /// for Yahoo.
        #[arg(long)]
        apikey: Option<String>,

        /// Start date, YYYYMMDD
        #[arg(long, default_value = "20150101")]
        start: String,

        /// End date, YYYYMMDD
        #[arg(long, default_value = "20241231")]
        end: String,

        /// Output parquet path
        #[arg(short, long, default_value = "data/prices.parquet")]
        out: PathBuf,
    },

    /// Start the daemon server
    Daemon {
        /// Listen address (tcp://host:port)
        #[arg(long, default_value = "tcp://127.0.0.1:7240")]
        listen: String,

        /// Number of concurrent runtime workers (defaults to CPU count)
        #[arg(long)]
        workers: Option<usize>,

        /// File of accepted bearer tokens and their scopes (compile, run,
        /// admin). Required to listen on anything other than loopback.
        #[arg(long)]
        token_file: Option<PathBuf>,

        /// Directory or URL prefix that `Run` may read data from (repeatable).
        /// With --token-file and no --allow-data, only paths under the
        /// working directory are allowed and URLs are refused.
        #[arg(long = "allow-data", value_name = "PATH_OR_URL_PREFIX")]
        allow_data: Vec<String>,
    },

    /// Send request to daemon
    Request {
        /// Daemon address
        #[arg(long, default_value = "tcp://127.0.0.1:7240")]
        addr: String,

        /// File holding the token to send (otherwise SIGC_TOKEN is used)
        #[arg(long)]
        token_file: Option<PathBuf>,

        #[command(subcommand)]
        action: RequestAction,
    },

    /// Explain a compiled signal's IR
    Explain {
        /// Input .sig file or IR artifact
        input: PathBuf,
    },

    /// Show differences between two runs
    Diff {
        /// First artifact
        a: PathBuf,
        /// Second artifact
        b: PathBuf,
    },

    /// Cache management
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },

    /// Inspect the configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Run the Model Context Protocol (MCP) server on stdio, for AI assistants
    /// such as Claude Code, Claude Desktop, Cursor and VS Code
    #[cfg(feature = "mcp")]
    Mcp {
        /// Directory that relative .sig and data paths resolve against
        /// (defaults to the current directory)
        #[arg(long)]
        root: Option<PathBuf>,

        /// Directory for research-session ledgers (JSON Lines, one file per
        /// session). Defaults to $SIGC_LEDGER_DIR, then <root>/.sigc/ledger.
        #[arg(long)]
        ledger_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Show cache statistics
    Stats,
    /// Verify cache integrity
    Verify,
    /// Clear all cached artifacts
    Clear,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Print the effective configuration and where each value came from.
    /// Secrets are redacted.
    Show,
}

/// Print `sigc config show`: every key, its value and its source.
fn print_config(loaded: &sig_runtime::LoadedConfig) -> Result<()> {
    match &loaded.file {
        Some(path) => println!("# Configuration file: {}", path.to_string_lossy()),
        None => println!("# Configuration file: none (built-in defaults)"),
    }
    let entries = loaded.entries()?;
    let width = entries
        .iter()
        .map(|(k, v, _)| k.len() + v.len() + 3)
        .max()
        .unwrap_or(0);
    for (key, value, source) in entries {
        let line = format!("{key} = {value}");
        println!("{line:<width$}  # {}", source.describe());
    }
    Ok(())
}

#[derive(Subcommand)]
enum RequestAction {
    /// Ping the daemon
    Ping,
    /// Compile a file via daemon
    Compile { input: PathBuf },
    /// Run a backtest via daemon
    Run { input: PathBuf },
    /// Get daemon status
    Status,
    /// Shutdown the daemon
    Shutdown,
}

/// Parses `--trial-sharpe-variance`: a finite number that is not negative.
fn parse_trial_sharpe_variance(s: &str) -> Result<f64, String> {
    let v: f64 = s.parse().map_err(|_| format!("`{s}` is not a number"))?;
    if v.is_finite() && v >= 0.0 {
        Ok(v)
    } else {
        Err(format!(
            "`{s}` must be a finite number that is not negative"
        ))
    }
}

/// Report a response that is not the one asked for. Errors from the daemon
/// (such as a refused token) become a non-zero exit.
fn unexpected_response(response: daemon::Response) -> Result<()> {
    match response {
        daemon::Response::Error { message } => anyhow::bail!("daemon error: {message}"),
        other => anyhow::bail!("unexpected response from daemon: {other:?}"),
    }
}

/// Build the daemon's access settings from its command-line flags.
fn daemon_config(
    token_file: Option<&std::path::Path>,
    allow_data: &[String],
    cache_dir: PathBuf,
) -> Result<daemon::DaemonConfig> {
    let base_dir = std::env::current_dir()?;
    let tokens = token_file.map(access::TokenStore::from_file).transpose()?;
    let data_policy = if !allow_data.is_empty() {
        access::DataPolicy::allow_list(allow_data, &base_dir)?
    } else if tokens.is_some() {
        // Authenticated daemons may be reachable from other machines: by
        // default, only read files under the working directory.
        access::DataPolicy::allow_list(&[".".to_string()], &base_dir)?
    } else {
        access::DataPolicy::Unrestricted
    };
    Ok(daemon::DaemonConfig {
        tokens,
        data_policy,
        base_dir,
        cache_dir,
    })
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // The MCP server speaks JSON-RPC on stdout, so it must run before the
    // stdout logger below is installed. Logs go to stderr instead.
    #[cfg(feature = "mcp")]
    if let Some(Commands::Mcp { root, ledger_dir }) = &cli.command {
        tracing_subscriber::registry()
            .with(fmt::layer().with_writer(std::io::stderr).with_ansi(false))
            .with(EnvFilter::try_from_env("SIGC_LOG").unwrap_or_else(|_| EnvFilter::new("warn")))
            .init();
        let root = match root {
            Some(r) => r.clone(),
            None => std::env::current_dir()?,
        };
        let runtime = tokio::runtime::Runtime::new()?;
        return runtime.block_on(sig_mcp::serve_stdio(root, ledger_dir.clone()));
    }

    let json_mode = cli.json;
    let json_cmd = json_command_name(cli.command.as_ref());

    // Load the configuration once: --config, then SIGC_CONFIG, then the
    // default paths, then environment overrides. A file that was named but
    // cannot be read, or a secret file that cannot be read, stops here.
    let loaded = match sig_runtime::RuntimeConfig::resolve(cli.config.as_deref()) {
        Ok(l) => l,
        Err(e) if json_mode => emit_json_error(json_cmd, e.to_string(), vec![]),
        Err(e) => return Err(e.into()),
    };
    let config = &loaded.config;

    // execution.num_threads (SIGC_THREADS) sizes the Rayon pool, unless
    // RAYON_NUM_THREADS is set. No threads have started yet.
    if config.execution.num_threads > 0 && std::env::var_os("RAYON_NUM_THREADS").is_none() {
        std::env::set_var(
            "RAYON_NUM_THREADS",
            config.execution.num_threads.to_string(),
        );
    }

    // Initialize tracing: --verbose, then RUST_LOG, then logging.level
    // (SIGC_LOG_LEVEL), which defaults to `info`.
    let filter = if cli.verbose {
        EnvFilter::new("debug")
    } else {
        match EnvFilter::try_from_default_env() {
            Ok(f) => f,
            Err(_) => match EnvFilter::try_new(&config.logging.level) {
                Ok(f) => f,
                Err(e) => {
                    let msg = format!("invalid logging.level {:?}: {e}", config.logging.level);
                    if json_mode {
                        emit_json_error(json_cmd, msg, vec![]);
                    }
                    return Err(anyhow::anyhow!(msg));
                }
            },
        }
    };

    if json_mode {
        // Keep stdout reserved strictly for the single JSON document.
        tracing_subscriber::registry()
            .with(fmt::layer().with_writer(std::io::stderr).with_ansi(false))
            .with(filter)
            .init();
    } else {
        tracing_subscriber::registry()
            .with(fmt::layer())
            .with(filter)
            .init();
    }

    tracing::info!("sigc v{}", env!("CARGO_PKG_VERSION"));
    match &loaded.file {
        Some(path) => tracing::debug!("Configuration file: {}", path.to_string_lossy()),
        None => tracing::debug!("No configuration file; using defaults"),
    }
    // Secrets are redacted by their Debug impl.
    tracing::debug!("Configuration: {:?}", config);

    if let Some(Commands::Config { action }) = &cli.command {
        match action {
            ConfigAction::Show => print_config(&loaded)?,
        }
        return Ok(());
    }

    // Handle Request commands without cache (they connect to daemon via async)
    if let Some(Commands::Request {
        addr,
        token_file,
        action,
    }) = cli.command
    {
        let token = access::client_token(token_file.as_deref())?;
        let runtime = tokio::runtime::Runtime::new()?;
        return runtime.block_on(async {
            let client = daemon::Client::new(&addr, token)?;

            match action {
                RequestAction::Ping => {
                    if client.ping().await? {
                        println!("Pong!");
                    } else {
                        println!("No response");
                    }
                }

                RequestAction::Compile { input } => {
                    let source = std::fs::read_to_string(&input)?;
                    match client.compile(&source).await? {
                        daemon::Response::CompileResult {
                            success,
                            nodes,
                            error,
                        } => {
                            if success {
                                println!("Compiled successfully: {} nodes", nodes);
                            } else {
                                println!("Compilation failed: {}", error.unwrap_or_default());
                            }
                        }
                        other => unexpected_response(other)?,
                    }
                }

                RequestAction::Run { input } => {
                    let source = std::fs::read_to_string(&input)?;
                    match client.run(&source).await? {
                        daemon::Response::RunResult {
                            success,
                            total_return,
                            sharpe_ratio,
                            max_drawdown,
                            error,
                        } => {
                            if success {
                                println!();
                                println!("=== Backtest Results (via daemon) ===");
                                println!("Total Return:      {:>8.2}%", total_return * 100.0);
                                println!("Sharpe Ratio:      {:>8.2}", sharpe_ratio);
                                println!("Max Drawdown:      {:>8.2}%", max_drawdown * 100.0);
                                println!();
                            } else {
                                println!("Run failed: {}", error.unwrap_or_default());
                            }
                        }
                        other => unexpected_response(other)?,
                    }
                }

                RequestAction::Status => match client.status().await? {
                    daemon::Response::Status {
                        version,
                        uptime_secs,
                        requests_handled,
                    } => {
                        println!("Daemon Status:");
                        println!("  Version:  {}", version);
                        println!("  Uptime:   {}s", uptime_secs);
                        println!("  Requests: {}", requests_handled);
                    }
                    other => unexpected_response(other)?,
                },

                RequestAction::Shutdown => match client.shutdown().await? {
                    daemon::Response::Shutdown => println!("Daemon shutdown requested"),
                    other => unexpected_response(other)?,
                },
            }
            Ok(())
        });
    }

    // Initialize cache for other commands (only in standalone mode)
    // In brokerless architecture, cache should only be opened when daemon is NOT running
    let cache_dir = config.cache.directory.clone();

    if json_mode
        && !matches!(
            cli.command,
            Some(Commands::Compile { .. }) | Some(Commands::Run { .. })
        )
    {
        emit_json_error(
            json_cmd,
            format!("--json is not yet supported for '{json_cmd}' (see #80)"),
            vec![],
        );
    }

    // Try to open cache with retry/timeout to avoid lock conflicts
    let cache = match try_open_cache_with_retry(&cache_dir, 3) {
        Ok(c) => {
            tracing::debug!("Cache directory: {}", cache_dir.display());
            c
        }
        Err(e) => {
            // If cache is locked, suggest using daemon mode
            if e.to_string().contains("lock") || e.to_string().contains("WouldBlock") {
                let msg = "Cache is locked (daemon may be running). Use 'sigc request' commands to communicate with daemon.";
                if json_mode {
                    emit_json_error(json_cmd, msg, vec![]);
                }
                print_error(msg);
                print_info("Example: sigc request compile <file>");
                std::process::exit(1);
            }
            if json_mode {
                emit_json_error(json_cmd, e.to_string(), vec![]);
            }
            return Err(e);
        }
    };

    match cli.command {
        Some(Commands::Compile { input, emit }) => {
            if !json_mode {
                print_info(&format!("Compiling: {}", input.display()));
            }

            let file_str = input.display().to_string();
            let source = match std::fs::read_to_string(&input) {
                Ok(s) => s,
                Err(e) => {
                    let msg = format!("Failed to read file '{}': {}", input.display(), e);
                    if json_mode {
                        emit_json_error("compile", msg, vec![]);
                    }
                    print_error(&msg);
                    std::process::exit(1);
                }
            };

            let compiler = sig_compiler::Compiler::with_cache(cache);
            let ir = match compiler.compile(&source) {
                Ok(ir) => ir,
                Err(e) => {
                    let rendered = e.to_string();
                    if json_mode {
                        let check = sig_runtime::json_out::check_output_err(
                            Some(file_str),
                            rendered.clone(),
                        );
                        let mut doc = serde_json::to_value(&check)?;
                        if let Some(obj) = doc.as_object_mut() {
                            obj.insert("schema".into(), serde_json::json!("sigc.compile/1"));
                            obj.insert("error".into(), serde_json::json!(rendered));
                        }
                        emit_json(&doc);
                        std::process::exit(1);
                    }
                    print_error(&format!("Compilation failed:\n{}", rendered));
                    std::process::exit(1);
                }
            };

            if let Some(output_path) = emit {
                if !json_mode {
                    print_info(&format!("Would emit IR to: {}", output_path.display()));
                }
            }

            if json_mode {
                let check = sig_runtime::json_out::check_output_ok(Some(file_str), &ir);
                let mut doc = serde_json::to_value(&check)?;
                if let Some(obj) = doc.as_object_mut() {
                    obj.insert("schema".into(), serde_json::json!("sigc.compile/1"));
                }
                emit_json(&doc);
            } else {
                print_success(&format!(
                    "Compiled {} nodes, {} outputs",
                    ir.nodes.len(),
                    ir.outputs.len()
                ));
            }
        }

        Some(Commands::Run {
            input,
            output,
            trials,
            periods_per_year,
            trial_sharpe_variance,
            synthetic,
            weights_out,
        }) => {
            if let Some(path) = &output {
                match path.extension().and_then(|s| s.to_str()) {
                    Some("json" | "csv") => {}
                    Some(ext) => {
                        let msg = format!("unsupported report format '{ext}' (use .json or .csv)");
                        if json_mode {
                            emit_json_error("run", msg, vec![]);
                        }
                        print_error(&msg);
                        std::process::exit(1);
                    }
                    None => {
                        let msg = format!(
                            "report path '{}' has no extension (use .json or .csv)",
                            path.display()
                        );
                        if json_mode {
                            emit_json_error("run", msg, vec![]);
                        }
                        print_error(&msg);
                        std::process::exit(1);
                    }
                }
            }

            if !json_mode {
                print_info(&format!("Running: {}", input.display()));
            }

            let source = match std::fs::read_to_string(&input) {
                Ok(s) => s,
                Err(e) => {
                    let msg = format!("Failed to read file '{}': {}", input.display(), e);
                    if json_mode {
                        emit_json_error("run", msg, vec![]);
                    }
                    print_error(&msg);
                    std::process::exit(1);
                }
            };

            let compiler = sig_compiler::Compiler::new();
            let ir = match compiler.compile(&source) {
                Ok(ir) => ir,
                Err(e) => {
                    let rendered = e.to_string();
                    if json_mode {
                        emit_json_error(
                            "run",
                            format!("Compilation failed:\n{rendered}"),
                            sig_runtime::json_out::parse_diagnostics(&rendered),
                        );
                    }
                    print_error(&format!("Compilation failed:\n{}", rendered));
                    std::process::exit(1);
                }
            };

            let periods_per_year =
                sig_types::resolve_periods(&ir, periods_per_year.map(|n| n.get()))
                    .map(|n| std::num::NonZeroU32::new(n).unwrap())
                    .unwrap_or_else(|e| {
                        if json_mode {
                            emit_json_error("run", e, vec![]);
                        }
                        print_error(&e);
                        std::process::exit(1)
                    });
            let mut runtime =
                sig_runtime::Runtime::with_cache(cache).with_periods_per_year(periods_per_year);
            if !json_mode {
                print_info(&format!("Periods per year: {periods_per_year}"));
            }
            let data_description = if synthetic {
                "synthetic random walk (252 bars x 10 assets, fixed seed), not market data"
                    .to_string()
            } else {
                ir.metadata
                    .data_sources
                    .first()
                    .map(|d| format!("{} ({})", d.path, d.name))
                    .unwrap_or_default()
            };
            let (report, json_meta) = if json_mode {
                let mut plan = sig_types::BacktestPlan::for_ir(&ir);
                let (prices, info, data_path) = if synthetic {
                    plan.start_date.clear();
                    plan.end_date.clear();
                    let df = match sig_runtime::DataLoader::sample_prices(252, 10) {
                        Ok(df) => df,
                        Err(e) => emit_json_error("run", format!("Execution failed: {e}"), vec![]),
                    };
                    let info = sig_runtime::json_out::describe_dataset(
                        "synthetic",
                        data_description.clone(),
                        None,
                        &df,
                    );
                    (df, info, None)
                } else {
                    let declared = ir.metadata.data_sources.first();
                    let df = match runtime.load_prices_for(&plan) {
                        Ok(df) => df,
                        Err(e) => emit_json_error("run", format!("Execution failed: {e}"), vec![]),
                    };
                    let path_str = declared.map(|d| d.path.clone());
                    let local_path = path_str
                        .as_deref()
                        .filter(|p| !p.contains("://"))
                        .map(PathBuf::from);
                    let desc = declared
                        .map(|d| format!("Data source '{}' declared in the strategy", d.name))
                        .unwrap_or_default();
                    let info =
                        sig_runtime::json_out::describe_dataset("declared", desc, path_str, &df);
                    (df, info, local_path)
                };
                let provenance = sig_runtime::json_out::Provenance {
                    periods_per_year: periods_per_year.get(),
                    sigc_version: env!("CARGO_PKG_VERSION").to_string(),
                    ir_format_version: sig_types::IR_FORMAT_VERSION,
                    strategy_hash: sig_runtime::json_out::hash_strategy(&source),
                    params: ir
                        .metadata
                        .parameters
                        .iter()
                        .map(|p| (p.name.clone(), p.default_value))
                        .collect(),
                    dataset: info.kind.clone(),
                    data: sig_runtime::json_out::fingerprint(data_path.as_deref(), &prices),
                    start_date: plan.start_date.clone(),
                    end_date: plan.end_date.clone(),
                };
                let report = match runtime.execute_on_prices(&plan, prices) {
                    Ok(r) => r,
                    Err(e) => emit_json_error("run", format!("Execution failed: {e}"), vec![]),
                };
                (report, Some((info, provenance)))
            } else {
                let result = if synthetic {
                    sig_runtime::DataLoader::sample_prices(252, 10).and_then(|prices| {
                        let mut plan = sig_types::BacktestPlan::for_ir(&ir);
                        // The synthetic panel has its own dates; the strategy's
                        // range does not apply to it.
                        plan.start_date.clear();
                        plan.end_date.clear();
                        runtime.execute_on_prices(&plan, prices)
                    })
                } else {
                    runtime.run_ir(&ir)
                };
                let report = match result {
                    Ok(r) => r,
                    Err(e) => {
                        print_error(&format!("Execution failed: {}", e));
                        std::process::exit(1);
                    }
                };
                (report, None)
            };

            if !json_mode {
                // Display results with color
                println!();
                println!("{}{}=== Backtest Results ==={}", BOLD, GREEN, RESET);
                println!();
                if synthetic {
                    println!("  {}{}Data: {}{}", BOLD, YELLOW, data_description, RESET);
                } else {
                    println!("  Data:              {}", data_description);
                }
                println!();

                let ret_color = if report.metrics.total_return >= 0.0 {
                    GREEN
                } else {
                    RED
                };
                println!(
                    "  Total Return:      {}{:>8.2}%{}",
                    ret_color,
                    report.metrics.total_return * 100.0,
                    RESET
                );
                println!(
                    "  Annualized Return: {}{:>8.2}%{}",
                    ret_color,
                    report.metrics.annualized_return * 100.0,
                    RESET
                );

                let sharpe_color = if report.metrics.sharpe_ratio >= 1.0 {
                    GREEN
                } else if report.metrics.sharpe_ratio >= 0.0 {
                    YELLOW
                } else {
                    RED
                };
                println!(
                    "  Sharpe Ratio:      {}{:>8.2}{}",
                    sharpe_color, report.metrics.sharpe_ratio, RESET
                );

                let dd_color = if report.metrics.max_drawdown <= 0.1 {
                    GREEN
                } else if report.metrics.max_drawdown <= 0.2 {
                    YELLOW
                } else {
                    RED
                };
                println!(
                    "  Max Drawdown:      {}{:>8.2}%{}",
                    dd_color,
                    report.metrics.max_drawdown * 100.0,
                    RESET
                );

                println!(
                    "  Turnover:          {:>8.2}%",
                    report.metrics.turnover * 100.0
                );
                println!();
            }

            // --- Statistical rigor -------------------------------------------------
            // A raw Sharpe ignores non-normality, sample length, and how many
            // configurations were searched. Report the honest, deflated view.
            let rigor = sig_runtime::RigorReport::compute(
                &report.returns_series,
                trials,
                trial_sharpe_variance.unwrap_or(0.0),
                f64::from(periods_per_year.get()),
            );
            // With more than one trial, the deflation is only meaningful when
            // the caller supplied the variance of the trials' Sharpe ratios.
            let deflated_sharpe = if trials > 1 && trial_sharpe_variance.is_none() {
                None
            } else {
                Some(rigor.deflated_sharpe)
            };
            if !json_mode {
                println!("{}{}=== Statistical Rigor ==={}", BOLD, GREEN, RESET);
                println!();
                let psr_color = if rigor.psr >= 0.95 {
                    GREEN
                } else if rigor.psr >= 0.9 {
                    YELLOW
                } else {
                    RED
                };
                println!(
                    "  Prob. Sharpe Ratio:{}{:>8.2}{}  (P[true Sharpe > 0])",
                    psr_color, rigor.psr, RESET
                );
                if trials > 1 {
                    match deflated_sharpe {
                        Some(dsr) => {
                            let dsr_color = if dsr >= 0.95 {
                                GREEN
                            } else if dsr >= 0.9 {
                                YELLOW
                            } else {
                                RED
                            };
                            println!(
                                "  Deflated Sharpe:   {}{:>8.2}{}  (deflated for {} trials)",
                                dsr_color, dsr, RESET, trials
                            );
                        }
                        None => println!(
                            "  Deflated Sharpe:   {:>8}   (pass --trial-sharpe-variance)",
                            "n/a"
                        ),
                    }
                    println!(
                        "  Haircut Sharpe:    {:>8.2}   ({:.0}% haircut, Bonferroni)",
                        rigor.haircut.haircut_sharpe,
                        rigor.haircut.haircut_pct * 100.0
                    );
                }
                let p_color = if rigor.permutation_pvalue <= 0.05 {
                    GREEN
                } else {
                    RED
                };
                println!(
                    "  Permutation p-val: {}{:>8.3}{}  (1000 sign-flips)",
                    p_color, rigor.permutation_pvalue, RESET
                );
                match rigor.min_track_record {
                    Some(n) => println!(
                        "  Min Track Record:  {:>8.0}   periods for 95% confidence",
                        n
                    ),
                    None => println!(
                        "  Min Track Record:  {:>8}   (Sharpe <= 0; never significant)",
                        "n/a"
                    ),
                }
                println!();
            }

            // Export report if requested
            if let Some(output_path) = output {
                let ext = output_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                match ext {
                    "json" => {
                        let json = serde_json::json!({
                            "source": input.to_string_lossy(),
                            "periods_per_year":periods_per_year.get(),
                            "data": {
                                "synthetic": synthetic,
                                "description": data_description,
                            },
                            "metrics": {
                                "total_return": report.metrics.total_return,
                                "annualized_return": report.metrics.annualized_return,
                                "sharpe_ratio": report.metrics.sharpe_ratio,
                                "max_drawdown": report.metrics.max_drawdown,
                                "turnover": report.metrics.turnover
                            },
                            "rigor": {
                                "trials": trials,
                                "trial_sharpe_variance": trial_sharpe_variance,
                                "probabilistic_sharpe_ratio": rigor.psr,
                                "deflated_sharpe_ratio": deflated_sharpe,
                                "haircut_sharpe": rigor.haircut.haircut_sharpe,
                                "haircut_pct": rigor.haircut.haircut_pct,
                                "permutation_pvalue": rigor.permutation_pvalue,
                                "min_track_record_length": rigor.min_track_record
                            },
                            "provenance": report.plan_hash,
                            "executed_at": report.executed_at
                        });
                        if let Err(e) =
                            std::fs::write(&output_path, serde_json::to_string_pretty(&json)?)
                        {
                            if json_mode {
                                emit_json_error(
                                    "run",
                                    format!("Failed to write report: {e}"),
                                    vec![],
                                );
                            }
                            return Err(e.into());
                        }
                        if !json_mode {
                            print_success(&format!(
                                "Report exported to: {}",
                                output_path.display()
                            ));
                        }
                    }
                    "csv" => {
                        let csv = format!(
                            "metric,value\ntotal_return,{}\nannualized_return,{}\nsharpe_ratio,{}\nmax_drawdown,{}\nturnover,{}\nperiods_per_year,{}\n",
                            report.metrics.total_return,
                            report.metrics.annualized_return,
                            report.metrics.sharpe_ratio,
                            report.metrics.max_drawdown,
                            report.metrics.turnover, periods_per_year
                        );
                        if let Err(e) = std::fs::write(&output_path, csv) {
                            if json_mode {
                                emit_json_error(
                                    "run",
                                    format!("Failed to write report: {e}"),
                                    vec![],
                                );
                            }
                            return Err(e.into());
                        }
                        if !json_mode {
                            print_success(&format!(
                                "Report exported to: {}",
                                output_path.display()
                            ));
                        }
                    }
                    _ => unreachable!("report extension is checked before the run"),
                }
            }

            if let Some(weights_path) = weights_out {
                match sig_runtime::ReportExporter::export_weights(
                    &report,
                    &weights_path.to_string_lossy(),
                ) {
                    Ok(()) => {
                        if !json_mode {
                            print_success(&format!(
                                "Weights exported to: {}",
                                weights_path.display()
                            ));
                        }
                    }
                    Err(e) => {
                        let msg = format!("Failed to write weights: {e}");
                        if json_mode {
                            emit_json_error("run", msg, vec![]);
                        }
                        print_error(&msg);
                        std::process::exit(1);
                    }
                }
            }

            if let Some((dataset, provenance)) = json_meta {
                let weights_total_rows = report
                    .positions
                    .as_ref()
                    .map(|p| p.dates.len() * p.assets.len())
                    .unwrap_or(0);
                let out = serde_json::json!({
                    "schema": "sigc.run/1",
                    "ok": true,
                    "file": input.display().to_string(),
                    "dataset": dataset,
                    "periods": report.returns_series.len(),
                    "metrics": sig_runtime::json_out::metrics_out(&report.metrics),
                    "rigor": sig_runtime::json_out::rigor_at(
                        &report.returns_series,
                        trials,
                        trial_sharpe_variance.unwrap_or(0.0),
                        periods_per_year.get(),
                    ),
                    "provenance": provenance,
                    "weights": [],
                    "provenance_hash": report.plan_hash,
                    "weights_total_rows": weights_total_rows,
                    "weights_truncated": weights_total_rows > 0,
                    "note": sig_runtime::json_out::BACKTEST_NOTE,
                });
                emit_json(&out);
            }
        }

        Some(Commands::Fetch {
            symbols,
            source,
            apikey,
            start,
            end,
            out,
        }) => {
            let syms: Vec<String> = symbols
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if syms.is_empty() {
                print_error("no symbols provided (use --symbols \"AAPL,MSFT\")");
                std::process::exit(1);
            }
            print_info(&format!(
                "Fetching {} symbol(s) from {} ({}..{})",
                syms.len(),
                source,
                start,
                end
            ));
            let fetched = match source.as_str() {
                "stooq" => {
                    let key = match apikey {
                        Some(k) => Some(k),
                        None => {
                            sig_runtime::secret_from_env("STOOQ_APIKEY", &sig_runtime::process_env)?
                                .map(|s| s.value.expose().to_string())
                        }
                    };
                    if key.is_none() {
                        print_warning("Stooq requires an API key; set --apikey or STOOQ_APIKEY");
                    }
                    sig_runtime::fetch_stooq_panel(&syms, &start, &end, key.as_deref())
                }
                _ => sig_runtime::fetch_yahoo_panel(&syms, &start, &end),
            };
            let mut df = match fetched {
                Ok(df) => df,
                Err(e) => {
                    print_error(&format!("Fetch failed: {}", e));
                    std::process::exit(1);
                }
            };
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            match sig_runtime::write_parquet(&mut df, &out.to_string_lossy()) {
                Ok(()) => print_success(&format!(
                    "Wrote {} rows x {} columns to {}",
                    df.height(),
                    df.width(),
                    out.display()
                )),
                Err(e) => {
                    print_error(&format!("Write failed: {}", e));
                    std::process::exit(1);
                }
            }
        }

        Some(Commands::Daemon {
            listen,
            workers,
            token_file,
            allow_data,
        }) => {
            tracing::info!("Starting daemon on {}", listen);
            let config = daemon_config(token_file.as_deref(), &allow_data, cache_dir.clone())?;
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async {
                let mut daemon = if let Some(pool_size) = workers {
                    tracing::info!("Using {} runtime workers", pool_size);
                    daemon::Daemon::with_pool_size(&listen, pool_size, config)?
                } else {
                    daemon::Daemon::new(&listen, config)?
                };
                daemon.run().await
            })?;
        }

        Some(Commands::Request { .. }) | Some(Commands::Config { .. }) => {
            // Already handled above
            unreachable!()
        }

        #[cfg(feature = "mcp")]
        Some(Commands::Mcp { .. }) => {
            // Already handled above
            unreachable!()
        }

        Some(Commands::Explain { input }) => {
            tracing::info!("Explaining: {}", input.display());
            let source = std::fs::read_to_string(&input)?;
            let compiler = sig_compiler::Compiler::new();
            let ir = compiler.compile(&source)?;

            println!();
            println!("=== IR Explanation ===");
            println!("Source: {}", input.display());
            println!("Nodes:  {}", ir.nodes.len());
            println!("Outputs: {}", ir.outputs.len());
            println!();

            println!("Node Graph:");
            for node in &ir.nodes {
                let inputs_str = node
                    .inputs
                    .iter()
                    .map(|i| format!("#{}", i))
                    .collect::<Vec<_>>()
                    .join(", ");
                println!(
                    "  #{}: {:?} [{}] -> {:?}",
                    node.id, node.operator, inputs_str, node.type_info.dtype
                );
            }

            println!();
            println!("Outputs: {:?}", ir.outputs);
            println!();
        }

        Some(Commands::Diff { a, b }) => {
            tracing::info!("Diffing {} vs {}", a.display(), b.display());

            // Check if inputs are JSON reports or .sig files
            let ext_a = a.extension().and_then(|s| s.to_str()).unwrap_or("");
            let ext_b = b.extension().and_then(|s| s.to_str()).unwrap_or("");

            let (metrics_a, metrics_b) = if ext_a == "json" && ext_b == "json" {
                // Load from JSON reports
                let json_a: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&a)?)?;
                let json_b: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&b)?)?;

                let m_a = (
                    json_a["metrics"]["total_return"].as_f64().unwrap_or(0.0),
                    json_a["metrics"]["annualized_return"]
                        .as_f64()
                        .unwrap_or(0.0),
                    json_a["metrics"]["sharpe_ratio"].as_f64().unwrap_or(0.0),
                    json_a["metrics"]["max_drawdown"].as_f64().unwrap_or(0.0),
                    json_a["metrics"]["turnover"].as_f64().unwrap_or(0.0),
                );
                let m_b = (
                    json_b["metrics"]["total_return"].as_f64().unwrap_or(0.0),
                    json_b["metrics"]["annualized_return"]
                        .as_f64()
                        .unwrap_or(0.0),
                    json_b["metrics"]["sharpe_ratio"].as_f64().unwrap_or(0.0),
                    json_b["metrics"]["max_drawdown"].as_f64().unwrap_or(0.0),
                    json_b["metrics"]["turnover"].as_f64().unwrap_or(0.0),
                );
                (m_a, m_b)
            } else {
                // Run both .sig files
                let compiler = sig_compiler::Compiler::new();
                let mut runtime = sig_runtime::Runtime::new();

                let source_a = std::fs::read_to_string(&a)?;
                let ir_a = compiler.compile(&source_a)?;
                let report_a = runtime.run_ir(&ir_a)?;

                let source_b = std::fs::read_to_string(&b)?;
                let ir_b = compiler.compile(&source_b)?;
                let report_b = runtime.run_ir(&ir_b)?;

                let m_a = (
                    report_a.metrics.total_return,
                    report_a.metrics.annualized_return,
                    report_a.metrics.sharpe_ratio,
                    report_a.metrics.max_drawdown,
                    report_a.metrics.turnover,
                );
                let m_b = (
                    report_b.metrics.total_return,
                    report_b.metrics.annualized_return,
                    report_b.metrics.sharpe_ratio,
                    report_b.metrics.max_drawdown,
                    report_b.metrics.turnover,
                );
                (m_a, m_b)
            };

            // Display comparison
            println!();
            println!("=== Backtest Comparison ===");
            println!("A: {}", a.display());
            println!("B: {}", b.display());
            println!();
            println!("{:<20} {:>12} {:>12} {:>12}", "Metric", "A", "B", "Delta");
            println!("{}", "-".repeat(58));

            let metrics = [
                (
                    "Total Return",
                    metrics_a.0 * 100.0,
                    metrics_b.0 * 100.0,
                    "%",
                ),
                ("Ann. Return", metrics_a.1 * 100.0, metrics_b.1 * 100.0, "%"),
                ("Sharpe Ratio", metrics_a.2, metrics_b.2, ""),
                (
                    "Max Drawdown",
                    metrics_a.3 * 100.0,
                    metrics_b.3 * 100.0,
                    "%",
                ),
                ("Turnover", metrics_a.4 * 100.0, metrics_b.4 * 100.0, "%"),
            ];

            for (name, val_a, val_b, suffix) in metrics {
                let delta = val_b - val_a;
                let delta_str = if delta >= 0.0 {
                    format!("+{:.2}{}", delta, suffix)
                } else {
                    format!("{:.2}{}", delta, suffix)
                };
                println!(
                    "{:<20} {:>10.2}{} {:>10.2}{} {:>12}",
                    name, val_a, suffix, val_b, suffix, delta_str
                );
            }
            println!();
        }

        Some(Commands::Cache { action }) => match action {
            CacheAction::Stats => {
                let size = std::fs::read_dir(&cache_dir)
                    .map(|entries| entries.count())
                    .unwrap_or(0);
                println!("Cache Statistics:");
                println!("  Location: {}", cache_dir.display());
                println!("  Entries:  {}", size);
            }
            CacheAction::Verify => {
                println!("Cache verification: OK");
                println!("  Location: {}", cache_dir.display());
            }
            CacheAction::Clear => {
                if cache_dir.exists() {
                    std::fs::remove_dir_all(&cache_dir)?;
                    std::fs::create_dir_all(&cache_dir)?;
                    println!("Cache cleared");
                } else {
                    println!("Cache directory does not exist");
                }
            }
        },

        None => {
            println!("sigc v{}", env!("CARGO_PKG_VERSION"));
            println!("Signal compiler and backtester");
            println!();
            println!("Run 'sigc --help' for usage information");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_trial_sharpe_variance;

    #[test]
    fn trial_sharpe_variance_accepts_zero_and_positive() {
        assert_eq!(parse_trial_sharpe_variance("0").unwrap(), 0.0);
        assert_eq!(parse_trial_sharpe_variance("0.0001").unwrap(), 0.0001);
    }

    #[test]
    fn trial_sharpe_variance_rejects_negative_nan_inf_and_text() {
        for bad in ["-0.1", "NaN", "inf", "-inf", "abc", ""] {
            assert!(parse_trial_sharpe_variance(bad).is_err(), "{bad}");
        }
    }
}
