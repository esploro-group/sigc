//! Compiler for sigc DSL
//!
//! Parses .sig files and produces typed IR.

pub mod ast;
pub mod diagnostics;
pub mod parser;

pub use diagnostics::{Diagnostic, DiagnosticCollector, LocationRange, Position, Severity};

use chumsky::Parser;
use sig_types::{
    DType, DataDecl as IrDataDecl, Ir, IrMetadata, IrNode, Operator, ParamDecl as IrParamDecl,
    Result, Shape, SigcError, Temporal, TypeAnnotation,
};
use std::collections::HashMap;

pub use ast::Program;

/// Compiler state and configuration
pub struct Compiler {
    cache: Option<sig_cache::Cache>,
}

impl Compiler {
    /// Create a new compiler instance
    pub fn new() -> Self {
        Compiler { cache: None }
    }

    /// Create a compiler with caching enabled
    pub fn with_cache(cache: sig_cache::Cache) -> Self {
        Compiler { cache: Some(cache) }
    }

    /// Parse source code to AST
    pub fn parse(&self, source: &str) -> Result<Program> {
        let parser = parser::parser();
        parser.parse(source).map_err(|errors| {
            let msg = errors
                .iter()
                .map(|e| {
                    let span = e.span();
                    let expected: Vec<String> = e
                        .expected()
                        .map(|c| match c {
                            Some(c) => format!("'{}'", c),
                            None => "end of input".to_string(),
                        })
                        .collect();
                    let found = e
                        .found()
                        .map(|c| format!("'{}'", c))
                        .unwrap_or_else(|| "end of input".to_string());

                    let detail = if expected.is_empty() {
                        format!("Unexpected {}", found)
                    } else {
                        format!("Expected {}, found {}", expected.join(" or "), found)
                    };

                    sig_types::format_error_with_context(source, span, &detail)
                })
                .collect::<Vec<_>>()
                .join("\n");
            SigcError::Parse(msg)
        })
    }

    /// Compile source code to IR
    pub fn compile(&self, source: &str) -> Result<Ir> {
        tracing::info!("Parsing source");

        // Check cache first
        let source_hash = sig_cache::Cache::hash(source.as_bytes());
        if let Some(ref cache) = self.cache {
            if let Ok(Some(ir)) = cache.get_ir(&source_hash) {
                tracing::info!("Cache hit for source hash {}", source_hash);
                return Ok(ir);
            }
        }

        // Parse to AST
        let program = self.parse(source)?;
        tracing::info!(
            "Parsed {} data, {} params, {} signals, {} portfolios",
            program.data.len(),
            program.params.len(),
            program.signals.len(),
            program.portfolios.len()
        );

        // Type check and lower to IR
        let ir = self.lower_to_ir(&program, source, &source_hash)?;
        tracing::info!("Lowered to {} IR nodes", ir.nodes.len());

        // Cache the compiled IR
        if let Some(ref cache) = self.cache {
            if let Err(e) = cache.put_ir(&source_hash, &ir) {
                tracing::warn!("Failed to cache IR: {}", e);
            }
        }

        Ok(ir)
    }

    /// Lower AST to IR
    fn lower_to_ir(&self, program: &Program, source: &str, source_hash: &str) -> Result<Ir> {
        let mut lowering = IrLowering::new(source);
        lowering.lower_program(program)?;

        let parameters: Vec<IrParamDecl> = lowering
            .params
            .iter()
            .map(|(name, value)| IrParamDecl {
                name: name.clone(),
                default_value: *value,
            })
            .collect();

        // Extract data sources from AST
        let data_sources: Vec<IrDataDecl> = program
            .data
            .iter()
            .map(|d| IrDataDecl {
                name: d.node.name.clone(),
                path: d.node.source.clone(),
            })
            .collect();

        Ok(Ir {
            nodes: lowering.nodes,
            outputs: lowering.outputs,
            metadata: IrMetadata {
                source_hash: source_hash.to_string(),
                compiled_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                compiler_version: env!("CARGO_PKG_VERSION").to_string(),
                parameters,
                data_sources,
                portfolio: lowering.portfolio,
            },
        })
    }
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

/// User-defined function stored for expansion
#[derive(Clone)]
struct UserFunction {
    params: Vec<ast::FunctionParam>,
    body: ast::Spanned<ast::Expr>,
}

/// User-defined macro stored for expansion
#[derive(Clone)]
struct UserMacro {
    params: Vec<ast::MacroParam>,
    body: Vec<ast::Spanned<ast::MacroStatement>>,
}

/// The expression a macro parameter default stands for.
fn macro_value_expr(value: &ast::MacroValue) -> ast::Expr {
    match value {
        ast::MacroValue::Expr(e) => e.clone(),
        ast::MacroValue::Number(n) => ast::Expr::Number(*n),
        ast::MacroValue::String(s) => ast::Expr::String(s.clone()),
        ast::MacroValue::Ident(s) => ast::Expr::Ident(s.clone()),
    }
}

/// Whether `s` looks like an ISO date, `YYYY-MM-DD`.
fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// How a built-in function takes its arguments: `data` inputs first (`None`
/// means any number, all of them inputs), then the operator's settings, in
/// this order. Settings can be given by position or by keyword, and must be
/// compile-time constants: a number, a `params:` name or arithmetic on them.
struct BuiltinSignature {
    data: Option<usize>,
    settings: &'static [&'static str],
}

fn builtin_signature(func: &str, positional: usize) -> Option<BuiltinSignature> {
    let sig = |data: usize, settings: &'static [&'static str]| {
        Some(BuiltinSignature {
            data: Some(data),
            settings,
        })
    };
    match func {
        "abs" | "sign" | "log" | "exp" | "sqrt" | "floor" | "ceil" | "not" | "is_nan" | "isnan"
        | "cumsum" | "cumprod" | "cummax" | "cummin" | "zscore" | "rank" | "rank_pct" | "scale"
        | "demean" | "median" | "mad" | "as_xs" => sig(1, &[]),
        "min" | "max" | "gt" | "lt" | "ge" | "le" | "eq" | "ne" | "and" | "or" | "vwap" => {
            sig(2, &[])
        }
        "where" | "if_else" => sig(3, &[]),
        "coalesce" | "neutralize" => Some(BuiltinSignature {
            data: None,
            settings: &[],
        }),
        "pow" => sig(1, &["exp"]),
        "clip" => sig(1, &["min", "max"]),
        "round" => sig(1, &["decimals"]),
        "fill_nan" | "fillna" => sig(1, &["value"]),
        "lag" | "ret" | "delta" => sig(1, &["periods"]),
        "rolling_mean" | "ts_mean" | "rolling_std" | "ts_std" | "rolling_sum" | "ts_sum"
        | "rolling_min" | "ts_min" | "rolling_max" | "ts_max" | "decay_linear" | "ts_argmax"
        | "ts_argmin" | "ts_rank" | "ts_skew" | "ts_kurt" | "ts_product" | "ts_zscore" | "rsi" => {
            sig(1, &["window"])
        }
        "ema" => sig(1, &["span"]),
        "winsor" => sig(1, &["p"]),
        "quantile" => sig(1, &["q"]),
        "bucket" | "ntile" => sig(1, &["n"]),
        "macd" | "macd_signal" | "macd_hist" => sig(1, &["fast", "slow", "signal"]),
        // Both ATR forms accept an optional trailing window.
        "atr" if positional >= 3 => sig(3, &["window"]),
        "atr" => sig(1, &["window"]),
        _ => None,
    }
}

/// Settings of a method call such as `x.long_short(top, bottom)`. The object
/// is the only data input.
fn method_settings(method: &str) -> Option<&'static [&'static str]> {
    match method {
        "long_short" => Some(&["top", "bottom"]),
        _ => None,
    }
}

/// Operator settings resolved to constants, by name.
type Settings = HashMap<&'static str, f64>;

/// IR lowering state
struct IrLowering {
    /// Source text, for error messages with a location.
    source: String,
    /// Compile-time constant values of `params:` names and of signal-local
    /// names assigned a constant, used to resolve operator settings.
    consts: HashMap<String, f64>,
    /// `params:` values in declaration order.
    params: Vec<(String, f64)>,
    /// The lowered `portfolio` block.
    portfolio: Option<sig_types::PortfolioSpec>,
    nodes: Vec<IrNode>,
    outputs: Vec<u64>,
    next_id: u64,
    symbols: HashMap<String, u64>,
    user_functions: HashMap<String, UserFunction>,
    user_macros: HashMap<String, UserMacro>,
    /// Macros being expanded, innermost last, to reject recursion.
    macro_stack: Vec<String>,
    /// Future-read horizon (`peek`) per node id — drives look-ahead detection.
    /// Ids without an entry (constants, params, data sources) are point-in-time
    /// safe by definition (`peek = 0`).
    peek: HashMap<u64, i64>,
}

impl IrLowering {
    fn new(source: &str) -> Self {
        IrLowering {
            source: source.to_string(),
            consts: HashMap::new(),
            params: Vec::new(),
            portfolio: None,
            nodes: Vec::new(),
            outputs: Vec::new(),
            next_id: 0,
            symbols: HashMap::new(),
            user_functions: HashMap::new(),
            user_macros: HashMap::new(),
            macro_stack: Vec::new(),
            peek: HashMap::new(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Push an IR node, propagating the temporal availability type:
    /// `out_peek = max(input peeks) + operator.temporal_shift()`.
    fn push_node(&mut self, id: u64, operator: Operator, inputs: Vec<u64>) {
        let in_peek = inputs
            .iter()
            .map(|i| self.peek.get(i).copied().unwrap_or(0))
            .max()
            .unwrap_or(0);
        let out_peek = in_peek + operator.temporal_shift();
        self.peek.insert(id, out_peek);
        self.nodes.push(IrNode {
            id,
            operator,
            inputs,
            type_info: TypeAnnotation {
                dtype: DType::Float64,
                shape: Shape::scalar(),
                temporal: Temporal::with_peek(out_peek),
            },
        });
    }

    fn lower_program(&mut self, program: &Program) -> Result<()> {
        // Register parameters. Each gets an id in declaration order, the
        // same order the engine assigns ids to `IrMetadata::parameters`.
        for param in &program.params {
            match self.eval_const(&param.node.value) {
                Some(value) => {
                    let id = self.alloc_id();
                    self.symbols.insert(param.node.name.clone(), id);
                    self.consts.insert(param.node.name.clone(), value);
                    self.params.push((param.node.name.clone(), value));
                }
                None => {
                    return Err(self.error_at(
                        param.span.clone(),
                        &format!(
                            "param '{}' must be a number (or arithmetic on numbers and \
                             earlier params)",
                            param.node.name
                        ),
                    ))
                }
            }
        }

        // Register data sources
        for data in &program.data {
            let id = self.alloc_id();
            self.symbols.insert(data.node.name.clone(), id);
        }

        // Register user-defined macros
        for mac in &program.macros {
            self.user_macros.insert(
                mac.node.name.clone(),
                UserMacro {
                    params: mac.node.params.clone(),
                    body: mac.node.body.clone(),
                },
            );
        }

        // Register user-defined functions
        for func in &program.functions {
            self.user_functions.insert(
                func.node.name.clone(),
                UserFunction {
                    params: func.node.params.clone(),
                    body: func.node.body.clone(),
                },
            );
        }

        // Lower signal blocks
        for signal in &program.signals {
            self.lower_signal_block(&signal.node)?;
        }

        match program.portfolios.as_slice() {
            [] => {}
            [portfolio] => self.lower_portfolio(portfolio)?,
            [_, second, ..] => {
                return Err(self.error_at(
                    second.span.clone(),
                    "only one portfolio block per program is supported",
                ))
            }
        }

        Ok(())
    }

    /// Lower a `portfolio` block. The runtime can trade exactly one shape:
    /// `<signal>.long_short(top, bottom)`, rebalanced every bar, with no
    /// costs. Anything else is an error rather than being silently ignored.
    fn lower_portfolio(&mut self, block: &ast::Spanned<ast::PortfolioBlock>) -> Result<()> {
        let p = &block.node;
        let unsupported =
            |what: &str| format!("portfolio '{}': {} is not supported yet", p.name, what);

        if let Some(costs) = &p.costs {
            return Err(self.error_at(
                costs.span.clone(),
                &unsupported("`costs` (backtests are frictionless)"),
            ));
        }

        let ast::Expr::MethodCall {
            object,
            method,
            args,
            kwargs,
        } = &p.weights.node
        else {
            return Err(self.error_at(
                p.weights.span.clone(),
                &format!(
                    "portfolio '{}': weights must be `<signal>.long_short(top, bottom)`",
                    p.name
                ),
            ));
        };
        if method != "long_short" {
            return Err(self.error_at(
                p.weights.span.clone(),
                &unsupported(&format!("the weighting method '{}'", method)),
            ));
        }
        let settings = self.bind_settings("long_short", &["top", "bottom"], args, kwargs)?;
        let long_pct = settings.get("top").copied().unwrap_or(0.2);
        let short_pct = settings.get("bottom").copied().unwrap_or(0.2);
        for (name, v) in [("top", long_pct), ("bottom", short_pct)] {
            if !(v > 0.0 && v <= 1.0) {
                return Err(self.error_at(
                    p.weights.span.clone(),
                    &format!(
                        "portfolio '{}': long_short {} must be in (0, 1], got {}",
                        p.name, name, v
                    ),
                ));
            }
        }
        if long_pct + short_pct > 1.0 {
            return Err(self.error_at(
                p.weights.span.clone(),
                &format!(
                    "portfolio '{}': long_short top + bottom must be at most 1, got {}",
                    p.name,
                    long_pct + short_pct
                ),
            ));
        }

        // `long_short` ranks across assets itself, so a monotone ranking
        // wrapper (`rank(x)`, `rank_pct(x)`) does not change the result.
        let mut signal = &object.node;
        while let ast::Expr::Call { func, args, kwargs } = signal {
            if (func == "rank" || func == "rank_pct") && args.len() == 1 && kwargs.is_empty() {
                signal = &args[0].node;
            } else {
                break;
            }
        }
        let id = self.lower_expr(signal)?;
        self.check_point_in_time(&p.name, id)?;
        let output = match self.outputs.iter().position(|o| *o == id) {
            Some(i) => i,
            None => {
                self.outputs.push(id);
                self.outputs.len() - 1
            }
        };

        let (mut start_date, mut end_date) = (None, None);
        if let Some(bt) = &p.backtest {
            let cfg = &bt.node;
            if !cfg.rebal.is_empty() && cfg.rebal != "1d" && cfg.rebal != "daily" {
                return Err(self.error_at(
                    bt.span.clone(),
                    &unsupported(&format!(
                        "rebal={} (the backtest rebalances every bar)",
                        cfg.rebal
                    )),
                ));
            }
            if let Some(b) = &cfg.benchmark {
                return Err(
                    self.error_at(bt.span.clone(), &unsupported(&format!("benchmark={}", b)))
                );
            }
            for d in [&cfg.from_date, &cfg.to_date] {
                if !d.is_empty() && !is_iso_date(d) {
                    return Err(self.error_at(
                        bt.span.clone(),
                        &format!(
                            "portfolio '{}': '{}' is not a date (use YYYY-MM-DD)",
                            p.name, d
                        ),
                    ));
                }
            }
            if !cfg.from_date.is_empty() && !cfg.to_date.is_empty() && cfg.from_date > cfg.to_date {
                return Err(self.error_at(
                    bt.span.clone(),
                    &format!(
                        "portfolio '{}': backtest starts ({}) after it ends ({})",
                        p.name, cfg.from_date, cfg.to_date
                    ),
                ));
            }
            start_date = Some(cfg.from_date.clone()).filter(|d| !d.is_empty());
            end_date = Some(cfg.to_date.clone()).filter(|d| !d.is_empty());
        }

        self.portfolio = Some(sig_types::PortfolioSpec {
            name: p.name.clone(),
            output,
            long_pct,
            short_pct,
            start_date,
            end_date,
        });
        Ok(())
    }

    /// Look-ahead-bias check: a traded or emitted signal must be
    /// point-in-time safe. If it transitively reads any future bar, reject
    /// it at compile time rather than letting the backtest silently report
    /// an unattainable result.
    fn check_point_in_time(&self, name: &str, id: u64) -> Result<()> {
        let peek = self.peek.get(&id).copied().unwrap_or(0);
        if peek > 0 {
            return Err(SigcError::Type(format!(
                "look-ahead bias: signal '{}' reads {} bar(s) of future data. \
                 A forward-looking operator (e.g. lag/ret/delta with a negative \
                 period) references bars not yet observable at decision time. \
                 Emitted signals must be point-in-time safe (peek <= 0).",
                name, peek
            )));
        }
        Ok(())
    }

    fn lower_signal_block(&mut self, signal: &ast::SignalBlock) -> Result<()> {
        let mut last_emit = None;

        for stmt in &signal.statements {
            match &stmt.node {
                ast::Statement::Assignment { name, value } => {
                    let id = self.lower_expr(value)?;
                    self.symbols.insert(name.clone(), id);
                    match self.eval_const(value) {
                        Some(v) => self.consts.insert(name.clone(), v),
                        None => self.consts.remove(name),
                    };
                }
                ast::Statement::Emit(expr) => {
                    let id = self.lower_expr(expr)?;
                    last_emit = Some(id);
                }
            }
        }

        if let Some(id) = last_emit {
            self.check_point_in_time(&signal.name, id)?;
            self.symbols.insert(signal.name.clone(), id);
            self.outputs.push(id);
        }

        Ok(())
    }

    fn lower_expr(&mut self, expr: &ast::Expr) -> Result<u64> {
        match expr {
            ast::Expr::Number(value) => {
                let id = self.alloc_id();
                self.push_node(id, Operator::Const { value: *value }, vec![]);
                Ok(id)
            }

            ast::Expr::Ident(name) => self.symbols.get(name).copied().ok_or_else(|| {
                // Find similar names for suggestion
                let similar: Vec<&String> = self
                    .symbols
                    .keys()
                    .filter(|k| {
                        // Simple similarity: same prefix or contains
                        k.starts_with(&name.chars().take(2).collect::<String>())
                            || name.starts_with(&k.chars().take(2).collect::<String>())
                            || k.contains(name)
                            || name.contains(k.as_str())
                    })
                    .take(3)
                    .collect();

                let msg = if similar.is_empty() {
                    format!("Undefined identifier: '{}'", name)
                } else {
                    format!(
                        "Undefined identifier: '{}'. Did you mean: {}?",
                        name,
                        similar
                            .iter()
                            .map(|s| format!("'{}'", s))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                SigcError::Type(msg)
            }),

            ast::Expr::BinOp { op, left, right } => {
                let left_id = self.lower_expr(&left.node)?;
                let right_id = self.lower_expr(&right.node)?;
                let id = self.alloc_id();

                let operator = match op {
                    ast::BinOp::Add => Operator::Add,
                    ast::BinOp::Sub => Operator::Sub,
                    ast::BinOp::Mul => Operator::Mul,
                    ast::BinOp::Div => Operator::Div,
                };

                self.push_node(id, operator, vec![left_id, right_id]);

                Ok(id)
            }

            ast::Expr::UnaryOp {
                op: ast::UnaryOp::Neg,
                expr,
            } => {
                let expr_id = self.lower_expr(&expr.node)?;
                let id = self.alloc_id();
                self.push_node(id, Operator::Neg, vec![expr_id]);
                Ok(id)
            }

            ast::Expr::Call { func, args, kwargs } => {
                // Check for user-defined function first
                if let Some(user_func) = self.user_functions.get(func).cloned() {
                    // Substitute parameters in function body
                    let substituted = self.substitute_params(&user_func, args, kwargs)?;
                    return self.lower_expr(&substituted);
                }

                if let Some(user_macro) = self.user_macros.get(func).cloned() {
                    return self.expand_macro(func, &user_macro, args, kwargs);
                }

                let Some(sig) = builtin_signature(func, args.len()) else {
                    // Unknown function: report it with suggestions.
                    return self.func_to_operator(func, 0, &Settings::new()).map(|_| 0);
                };
                // `neutralize(x, by=groups)`: the group series is a data
                // input, not a setting.
                let (args, kwargs) = if func == "neutralize" {
                    let mut args = args.clone();
                    let mut rest = Vec::new();
                    for (k, v) in kwargs {
                        if k == "by" {
                            args.push(v.clone());
                        } else {
                            rest.push((k.clone(), v.clone()));
                        }
                    }
                    (args, rest)
                } else {
                    (args.clone(), kwargs.clone())
                };
                let n_data = sig.data.unwrap_or(args.len());
                if args.len() < n_data {
                    return Err(SigcError::Type(format!(
                        "{}() takes {} input(s), got {}",
                        func,
                        n_data,
                        args.len()
                    )));
                }
                let settings = self.bind_settings(func, sig.settings, &args[n_data..], &kwargs)?;

                let arg_ids: Vec<u64> = args[..n_data]
                    .iter()
                    .map(|a| self.lower_expr(&a.node))
                    .collect::<Result<_>>()?;

                let id = self.alloc_id();
                let operator = self.func_to_operator(func, n_data, &settings)?;

                self.push_node(id, operator, arg_ids);

                Ok(id)
            }

            ast::Expr::MethodCall {
                object,
                method,
                args,
                kwargs,
            } => {
                let Some(names) = method_settings(method) else {
                    return Err(SigcError::Type(format!("Unknown method: {}", method)));
                };
                let settings = self.bind_settings(method, names, args, kwargs)?;
                let obj_id = self.lower_expr(&object.node)?;

                let id = self.alloc_id();
                let operator = self.method_to_operator(method, &settings)?;

                self.push_node(id, operator, vec![obj_id]);

                Ok(id)
            }

            ast::Expr::String(_) => Ok(self.alloc_id()),
        }
    }

    fn func_to_operator(&self, func: &str, n_data: usize, kwargs: &Settings) -> Result<Operator> {
        match func {
            // Arithmetic
            "abs" => Ok(Operator::Abs),
            "sign" => Ok(Operator::Sign),
            "log" => Ok(Operator::Log),
            "exp" => Ok(Operator::Exp),
            "pow" => {
                let exp = self.get_float_kwarg(kwargs, "exp").unwrap_or(2.0);
                Ok(Operator::Pow { exponent: exp })
            }
            "clip" => {
                let min = self
                    .get_float_kwarg(kwargs, "min")
                    .unwrap_or(f64::NEG_INFINITY);
                let max = self.get_float_kwarg(kwargs, "max").unwrap_or(f64::INFINITY);
                Ok(Operator::Clip { min, max })
            }
            "sqrt" => Ok(Operator::Sqrt),
            "floor" => Ok(Operator::Floor),
            "ceil" => Ok(Operator::Ceil),
            "round" => {
                let decimals = self.get_int_kwarg(kwargs, "decimals")?.unwrap_or(0);
                Ok(Operator::Round { decimals })
            }
            "min" => Ok(Operator::Min),
            "max" => Ok(Operator::Max),

            // Comparison
            "gt" => Ok(Operator::Gt),
            "lt" => Ok(Operator::Lt),
            "ge" => Ok(Operator::Ge),
            "le" => Ok(Operator::Le),
            "eq" => Ok(Operator::Eq),
            "ne" => Ok(Operator::Ne),

            // Logical
            "and" => Ok(Operator::And),
            "or" => Ok(Operator::Or),
            "not" => Ok(Operator::Not),
            "where" | "if_else" => Ok(Operator::Where),

            // Data handling
            "is_nan" | "isnan" => Ok(Operator::IsNan),
            "fill_nan" | "fillna" => {
                let value = self.get_float_kwarg(kwargs, "value").unwrap_or(0.0);
                Ok(Operator::FillNan { value })
            }
            "coalesce" => Ok(Operator::Coalesce),
            "cumsum" => Ok(Operator::Cumsum),
            "cumprod" => Ok(Operator::Cumprod),
            "cummax" => Ok(Operator::Cummax),
            "cummin" => Ok(Operator::Cummin),

            // Time series
            "lag" => {
                let periods = self.get_int_kwarg(kwargs, "periods")?.unwrap_or(1);
                Ok(Operator::Lag { periods })
            }
            "ret" => {
                let periods = self.get_int_kwarg(kwargs, "periods")?.unwrap_or(1);
                Ok(Operator::Ret { periods })
            }
            "delta" => {
                let periods = self.get_int_kwarg(kwargs, "periods")?.unwrap_or(1);
                Ok(Operator::Delta { periods })
            }
            "rolling_mean" | "ts_mean" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::RollingMean { window })
            }
            "rolling_std" | "ts_std" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::RollingStd { window })
            }
            "rolling_sum" | "ts_sum" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::RollingSum { window })
            }
            "rolling_min" | "ts_min" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::RollingMin { window })
            }
            "rolling_max" | "ts_max" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::RollingMax { window })
            }
            "decay_linear" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::DecayLinear { window })
            }
            "ema" => {
                let span = self.get_ta_lib_window_kwarg(func, kwargs, "span", 20)?;
                Ok(Operator::Ema { span })
            }
            "ts_argmax" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsArgmax { window })
            }
            "ts_argmin" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsArgmin { window })
            }
            "ts_rank" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsRank { window })
            }
            "ts_skew" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsSkew { window })
            }
            "ts_kurt" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsKurt { window })
            }
            "ts_product" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsProduct { window })
            }
            "ts_zscore" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 20)?;
                Ok(Operator::TsZscore { window })
            }

            // Cross-sectional
            "zscore" => Ok(Operator::Zscore),
            "rank" => Ok(Operator::Rank),
            "rank_pct" => Ok(Operator::RankPct),
            "scale" => Ok(Operator::Scale),
            "demean" => Ok(Operator::Demean),
            "winsor" => {
                let p = self.get_float_kwarg(kwargs, "p").unwrap_or(0.01);
                Ok(Operator::Winsor {
                    lower: p,
                    upper: 1.0 - p,
                })
            }
            "neutralize" => {
                let groups = vec![];
                Ok(Operator::Neutralize { groups })
            }
            "quantile" => {
                let q = self.get_float_kwarg(kwargs, "q").unwrap_or(0.5);
                Ok(Operator::Quantile { q })
            }
            "bucket" | "ntile" => {
                let n = self.get_window_kwarg(func, kwargs, "n", 5)?;
                Ok(Operator::Bucket { n })
            }
            "median" => Ok(Operator::Median),
            "mad" => Ok(Operator::Mad),

            // Aliases
            "as_xs" => Ok(Operator::Demean),

            // Technical indicators
            "rsi" => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 14)?;
                Ok(Operator::Rsi { window })
            }
            "macd" | "macd_signal" | "macd_hist" => {
                let fast = self.get_ta_lib_window_kwarg(func, kwargs, "fast", 12)?;
                let slow = self.get_ta_lib_window_kwarg(func, kwargs, "slow", 26)?;
                let signal = self.get_ta_lib_window_kwarg(func, kwargs, "signal", 9)?;
                Ok(match func {
                    "macd_signal" => Operator::MacdSignal { fast, slow, signal },
                    "macd_hist" => Operator::MacdHist { fast, slow, signal },
                    _ => Operator::Macd { fast, slow, signal },
                })
            }
            "atr" if n_data == 3 => {
                let window = self.get_ta_lib_window_kwarg(func, kwargs, "window", 14)?;
                Ok(Operator::AtrHlc { window })
            }
            "atr" => {
                let window = self.get_window_kwarg(func, kwargs, "window", 14)?;
                Ok(Operator::Atr { window })
            }
            "vwap" => Ok(Operator::Vwap),

            _ => {
                // Suggest similar function names
                let known = vec![
                    "abs",
                    "sign",
                    "log",
                    "exp",
                    "pow",
                    "clip",
                    "sqrt",
                    "floor",
                    "ceil",
                    "round",
                    "min",
                    "max",
                    "gt",
                    "lt",
                    "ge",
                    "le",
                    "eq",
                    "ne",
                    "and",
                    "or",
                    "not",
                    "where",
                    "is_nan",
                    "fill_nan",
                    "coalesce",
                    "cumsum",
                    "cumprod",
                    "cummax",
                    "cummin",
                    "lag",
                    "ret",
                    "delta",
                    "rolling_mean",
                    "rolling_std",
                    "rolling_sum",
                    "rolling_min",
                    "rolling_max",
                    "decay_linear",
                    "ema",
                    "ts_argmax",
                    "ts_argmin",
                    "ts_rank",
                    "ts_skew",
                    "ts_kurt",
                    "ts_product",
                    "ts_zscore",
                    "zscore",
                    "rank",
                    "rank_pct",
                    "scale",
                    "demean",
                    "winsor",
                    "neutralize",
                    "quantile",
                    "bucket",
                    "median",
                    "mad",
                    "rsi",
                    "macd",
                    "macd_signal",
                    "macd_hist",
                    "atr",
                    "vwap",
                ];
                let similar: Vec<&str> = known
                    .iter()
                    .filter(|k| {
                        k.contains(func)
                            || func.contains(*k)
                            || k.starts_with(&func.chars().take(3).collect::<String>())
                    })
                    .take(3)
                    .cloned()
                    .collect();

                let msg = if similar.is_empty() {
                    format!("Unknown function: '{}'", func)
                } else {
                    format!(
                        "Unknown function: '{}'. Did you mean: {}?",
                        func,
                        similar
                            .iter()
                            .map(|s| format!("'{}'", s))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                Err(SigcError::Type(msg))
            }
        }
    }

    fn method_to_operator(&self, method: &str, kwargs: &Settings) -> Result<Operator> {
        match method {
            "long_short" => {
                let top = self.get_float_kwarg(kwargs, "top").unwrap_or(0.2);
                let bottom = self.get_float_kwarg(kwargs, "bottom").unwrap_or(0.2);
                Ok(Operator::LongShort {
                    long_pct: top,
                    short_pct: bottom,
                })
            }
            _ => Err(SigcError::Type(format!("Unknown method: {}", method))),
        }
    }

    /// Format an error that points at `span` in the source.
    fn error_at(&self, span: ast::Span, message: &str) -> SigcError {
        let span = span.start.min(self.source.len())..span.end.min(self.source.len());
        SigcError::Type(sig_types::format_error_with_context(
            &self.source,
            span,
            message,
        ))
    }

    /// Evaluate a compile-time constant: a number, a `params:` name, a
    /// signal-local name assigned a constant, or arithmetic on those.
    fn eval_const(&self, expr: &ast::Expr) -> Option<f64> {
        match expr {
            ast::Expr::Number(n) => Some(*n),
            ast::Expr::Ident(name) => self.consts.get(name).copied(),
            ast::Expr::UnaryOp {
                op: ast::UnaryOp::Neg,
                expr,
            } => self.eval_const(&expr.node).map(|v| -v),
            ast::Expr::BinOp { op, left, right } => {
                let l = self.eval_const(&left.node)?;
                let r = self.eval_const(&right.node)?;
                Some(match op {
                    ast::BinOp::Add => l + r,
                    ast::BinOp::Sub => l - r,
                    ast::BinOp::Mul => l * r,
                    ast::BinOp::Div => l / r,
                })
            }
            _ => None,
        }
    }

    /// Bind the settings of an operator call: positional arguments after the
    /// data inputs first, in the order of `names`, then keywords. Unknown or
    /// repeated keywords, too many arguments and values that are not
    /// compile-time constants are errors.
    fn bind_settings(
        &self,
        func: &str,
        names: &'static [&'static str],
        positional: &[ast::Spanned<ast::Expr>],
        kwargs: &[(String, ast::Spanned<ast::Expr>)],
    ) -> Result<Settings> {
        let accepted = if names.is_empty() {
            format!("{}() takes no settings", func)
        } else {
            format!(
                "{}() accepts: {}",
                func,
                names
                    .iter()
                    .map(|n| format!("'{}'", n))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        if positional.len() > names.len() {
            let extra = &positional[names.len()];
            return Err(self.error_at(
                extra.span.clone(),
                &format!(
                    "too many arguments to {}(): {} given after its input(s); {}",
                    func,
                    positional.len(),
                    accepted
                ),
            ));
        }
        let mut settings = Settings::new();
        let mut set = |name: &'static str, value: &ast::Spanned<ast::Expr>| -> Result<()> {
            if settings.contains_key(name) {
                return Err(self.error_at(
                    value.span.clone(),
                    &format!("{}(): '{}' is given more than once", func, name),
                ));
            }
            let v = self.eval_const(&value.node).ok_or_else(|| {
                self.error_at(
                    value.span.clone(),
                    &format!(
                        "{}(): '{}' must be a constant: a number, a name from `params:`, \
                         or arithmetic on them",
                        func, name
                    ),
                )
            })?;
            settings.insert(name, v);
            Ok(())
        };
        for (name, value) in names.iter().zip(positional) {
            set(name, value)?;
        }
        for (key, value) in kwargs {
            // `clip(x, lo=.., hi=..)` is the documented spelling.
            let key = match (func, key.as_str()) {
                ("clip", "lo") => "min",
                ("clip", "hi") => "max",
                (_, k) => k,
            };
            match names.iter().find(|n| **n == key) {
                Some(name) => set(name, value)?,
                None => {
                    return Err(self.error_at(
                        value.span.clone(),
                        &format!("unknown keyword '{}' for {}(); {}", key, func, accepted),
                    ))
                }
            }
        }
        Ok(settings)
    }

    fn get_int_kwarg(&self, kwargs: &Settings, name: &str) -> Result<Option<i32>> {
        match kwargs.get(name) {
            None => Ok(None),
            Some(v) if v.fract() != 0.0 || !v.is_finite() => Err(SigcError::Type(format!(
                "'{}' must be a whole number, got {}",
                name, v
            ))),
            Some(v) => Ok(Some(*v as i32)),
        }
    }

    /// Read an integer setting that must be at least 1 (a window, span,
    /// bucket count or MACD period). Zero or negative values are rejected at
    /// compile time; a missing setting keeps its default.
    fn get_window_kwarg(
        &self,
        func: &str,
        kwargs: &Settings,
        name: &str,
        default: usize,
    ) -> Result<usize> {
        match self.get_int_kwarg(kwargs, name)? {
            None => Ok(default),
            Some(value) if value < 1 => Err(SigcError::Type(format!(
                "{}: {} must be at least 1, got {}",
                func, name, value
            ))),
            Some(value) => Ok(value as usize),
        }
    }

    /// For operators the runtime computes with TA-Lib, whose periods stop at 100000.
    fn get_ta_lib_window_kwarg(
        &self,
        func: &str,
        kwargs: &Settings,
        name: &str,
        default: usize,
    ) -> Result<usize> {
        let value = self.get_window_kwarg(func, kwargs, name, default)?;
        if value > 100_000 {
            return Err(SigcError::Type(format!(
                "{}: {} must be at most 100000, got {}",
                func, name, value
            )));
        }
        Ok(value)
    }

    fn get_float_kwarg(&self, kwargs: &Settings, name: &str) -> Option<f64> {
        kwargs.get(name).copied()
    }

    /// Expand a call to a user-defined macro into the caller's graph.
    ///
    /// Arguments bind like operator settings: positional ones in parameter
    /// order, then keywords; a missing argument takes the parameter's
    /// default. Arguments are evaluated in the caller's scope, then the body's
    /// `let`s are lowered in order in a scope of their own and the value of
    /// the final `emit` is the result. The macro's names do not leak out.
    fn expand_macro(
        &mut self,
        name: &str,
        mac: &UserMacro,
        args: &[ast::Spanned<ast::Expr>],
        kwargs: &[(String, ast::Spanned<ast::Expr>)],
    ) -> Result<u64> {
        if self.macro_stack.iter().any(|m| m == name) {
            return Err(SigcError::Type(format!(
                "macro '{}' calls itself (directly or through another macro); \
                 recursive macros are not supported",
                name
            )));
        }

        let accepted = mac
            .params
            .iter()
            .map(|p| format!("'{}'", p.name))
            .collect::<Vec<_>>()
            .join(", ");

        // Bind arguments to parameters.
        let mut bound: Vec<Option<(ast::Expr, Option<ast::Span>)>> = vec![None; mac.params.len()];
        if args.len() > mac.params.len() {
            let extra = &args[mac.params.len()];
            return Err(self.error_at(
                extra.span.clone(),
                &format!(
                    "too many arguments to macro '{}': {} given, it takes {} ({})",
                    name,
                    args.len(),
                    mac.params.len(),
                    accepted
                ),
            ));
        }
        for (slot, arg) in bound.iter_mut().zip(args) {
            *slot = Some((arg.node.clone(), Some(arg.span.clone())));
        }
        for (key, value) in kwargs {
            match mac.params.iter().position(|p| &p.name == key) {
                None => {
                    return Err(self.error_at(
                        value.span.clone(),
                        &format!(
                            "unknown keyword '{}' for macro '{}'; it accepts: {}",
                            key, name, accepted
                        ),
                    ))
                }
                Some(i) if bound[i].is_some() => {
                    return Err(self.error_at(
                        value.span.clone(),
                        &format!("macro '{}': '{}' is given more than once", name, key),
                    ))
                }
                Some(i) => bound[i] = Some((value.node.clone(), Some(value.span.clone()))),
            }
        }

        // Check each argument against its parameter type and evaluate it in
        // the caller's scope.
        let mut values: Vec<(String, u64, Option<f64>)> = Vec::new();
        // `string` arguments, and `number` arguments that are not a plain
        // name, are substituted into the body as literals, as if written
        // there.
        let mut inlined: HashMap<String, ast::Expr> = HashMap::new();
        for (param, slot) in mac.params.iter().zip(bound) {
            let (arg, span) = match slot {
                Some(bound) => bound,
                None => match &param.default {
                    Some(default) => (macro_value_expr(default), None),
                    None => {
                        return Err(SigcError::Type(format!(
                            "macro '{}': missing argument '{}' (it has no default)",
                            name, param.name
                        )))
                    }
                },
            };
            let type_error = |this: &Self, expected: &str| {
                let msg = format!(
                    "macro '{}': parameter '{}' expects {}",
                    name, param.name, expected
                );
                match &span {
                    Some(span) => this.error_at(span.clone(), &msg),
                    None => SigcError::Type(format!("{} (its default does not)", msg)),
                }
            };
            match param.kind {
                ast::MacroParamKind::Expr => {
                    if matches!(arg, ast::Expr::String(_)) {
                        return Err(type_error(self, "an expression, not a string"));
                    }
                }
                ast::MacroParamKind::Number => {
                    let Some(value) = self.eval_const(&arg) else {
                        return Err(type_error(
                            self,
                            "a number: a numeric literal, a name from `params:`, or \
                             arithmetic on them",
                        ));
                    };
                    if !matches!(arg, ast::Expr::Ident(_)) {
                        inlined.insert(param.name.clone(), ast::Expr::Number(value));
                        continue;
                    }
                }
                ast::MacroParamKind::Ident => {
                    if !matches!(arg, ast::Expr::Ident(_)) {
                        return Err(type_error(self, "a plain name (an identifier)"));
                    }
                }
                ast::MacroParamKind::String => {
                    if !matches!(arg, ast::Expr::String(_)) {
                        return Err(type_error(self, "a string literal"));
                    }
                    inlined.insert(param.name.clone(), arg);
                    continue;
                }
            }
            let id = self.lower_expr(&arg)?;
            values.push((param.name.clone(), id, self.eval_const(&arg)));
        }

        // Lower the body in its own scope, then restore the caller's.
        let saved_symbols = self.symbols.clone();
        let saved_consts = self.consts.clone();
        for (param, id, value) in values {
            self.symbols.insert(param.clone(), id);
            match value {
                Some(v) => self.consts.insert(param, v),
                None => self.consts.remove(&param),
            };
        }
        self.macro_stack.push(name.to_string());
        for param in inlined.keys() {
            self.symbols.remove(param);
            self.consts.remove(param);
        }
        let result = self.lower_macro_body(name, mac, inlined);
        self.macro_stack.pop();
        self.symbols = saved_symbols;
        self.consts = saved_consts;

        result.map_err(|e| match e {
            SigcError::Type(msg) if !msg.starts_with("in macro ") => {
                SigcError::Type(format!("in macro '{}': {}", name, msg))
            }
            other => other,
        })
    }

    /// Lower a macro body whose parameters are already bound: each `let` in
    /// order, then the final `emit`, whose node id is returned.
    fn lower_macro_body(
        &mut self,
        name: &str,
        mac: &UserMacro,
        mut inlined: HashMap<String, ast::Expr>,
    ) -> Result<u64> {
        for (i, stmt) in mac.body.iter().enumerate() {
            match &stmt.node {
                ast::MacroStatement::Let { name: var, value } => {
                    let value = self.substitute_expr(value, &inlined);
                    let id = self.lower_expr(&value)?;
                    self.symbols.insert(var.clone(), id);
                    match self.eval_const(&value) {
                        Some(v) => self.consts.insert(var.clone(), v),
                        None => self.consts.remove(var),
                    };
                    inlined.remove(var);
                }
                ast::MacroStatement::Emit(expr) => {
                    if let Some(next) = mac.body.get(i + 1) {
                        return Err(self.error_at(
                            next.span.clone(),
                            &format!("macro '{}': `emit` must be its last statement", name),
                        ));
                    }
                    let expr = self.substitute_expr(expr, &inlined);
                    return self.lower_expr(&expr);
                }
            }
        }
        Err(SigcError::Type(format!(
            "macro '{}' has no `emit`; its last statement must be `emit <expression>`",
            name
        )))
    }

    /// Substitute parameters in a user-defined function body
    fn substitute_params(
        &self,
        func: &UserFunction,
        args: &[ast::Spanned<ast::Expr>],
        kwargs: &[(String, ast::Spanned<ast::Expr>)],
    ) -> Result<ast::Expr> {
        // Build parameter -> expression mapping
        let mut param_map: HashMap<String, ast::Expr> = HashMap::new();

        // First, set defaults
        for param in &func.params {
            if let Some(default) = &param.default {
                param_map.insert(param.name.clone(), default.clone());
            }
        }

        // Then, apply positional arguments
        for (i, arg) in args.iter().enumerate() {
            if i < func.params.len() {
                param_map.insert(func.params[i].name.clone(), arg.node.clone());
            }
        }

        // Finally, apply keyword arguments
        for (name, value) in kwargs {
            param_map.insert(name.clone(), value.node.clone());
        }

        // Substitute in the body
        Ok(self.substitute_expr(&func.body.node, &param_map))
    }

    /// Recursively substitute parameters in an expression
    fn substitute_expr(
        &self,
        expr: &ast::Expr,
        param_map: &HashMap<String, ast::Expr>,
    ) -> ast::Expr {
        match expr {
            ast::Expr::Ident(name) => {
                if let Some(replacement) = param_map.get(name) {
                    replacement.clone()
                } else {
                    expr.clone()
                }
            }
            ast::Expr::BinOp { op, left, right } => ast::Expr::BinOp {
                op: *op,
                left: Box::new(ast::Spanned::new(
                    self.substitute_expr(&left.node, param_map),
                    left.span.clone(),
                )),
                right: Box::new(ast::Spanned::new(
                    self.substitute_expr(&right.node, param_map),
                    right.span.clone(),
                )),
            },
            ast::Expr::UnaryOp { op, expr: inner } => ast::Expr::UnaryOp {
                op: *op,
                expr: Box::new(ast::Spanned::new(
                    self.substitute_expr(&inner.node, param_map),
                    inner.span.clone(),
                )),
            },
            ast::Expr::Call { func, args, kwargs } => ast::Expr::Call {
                func: func.clone(),
                args: args
                    .iter()
                    .map(|a| {
                        ast::Spanned::new(self.substitute_expr(&a.node, param_map), a.span.clone())
                    })
                    .collect(),
                kwargs: kwargs
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            ast::Spanned::new(
                                self.substitute_expr(&v.node, param_map),
                                v.span.clone(),
                            ),
                        )
                    })
                    .collect(),
            },
            ast::Expr::MethodCall {
                object,
                method,
                args,
                kwargs,
            } => ast::Expr::MethodCall {
                object: Box::new(ast::Spanned::new(
                    self.substitute_expr(&object.node, param_map),
                    object.span.clone(),
                )),
                method: method.clone(),
                args: args
                    .iter()
                    .map(|a| {
                        ast::Spanned::new(self.substitute_expr(&a.node, param_map), a.span.clone())
                    })
                    .collect(),
                kwargs: kwargs
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            ast::Spanned::new(
                                self.substitute_expr(&v.node, param_map),
                                v.span.clone(),
                            ),
                        )
                    })
                    .collect(),
            },
            // Literals don't need substitution
            _ => expr.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACRO: &str = "macro momentum_signal(px: expr, lookback: number = 20):
  let r = ret(px, lookback)
  let normalized = zscore(r)
  emit normalized

";

    fn program(macros: &str, signal: &str) -> String {
        format!(
            "data:\n  prices: load csv from \"prices.csv\"\n\nparams:\n  lb = 30\n\n{}signal main:\n{}\n",
            macros, signal
        )
    }

    fn compile(source: &str) -> Result<Ir> {
        Compiler::new().compile(source)
    }

    /// The operators of the IR, in node order: the graph a program lowers to.
    fn ops(ir: &Ir) -> Vec<Operator> {
        ir.nodes.iter().map(|n| n.operator.clone()).collect()
    }

    fn output_op(ir: &Ir) -> Operator {
        let id = ir.outputs[0];
        ir.nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap()
            .operator
            .clone()
    }

    fn err(source: &str) -> String {
        match compile(source) {
            Ok(_) => panic!("expected a compile error"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn macro_expands_like_the_inline_computation() {
        let ir = compile(&program(MACRO, "  emit momentum_signal(prices, 60)")).unwrap();
        let inline = compile(&program("", "  emit zscore(ret(prices, 60))")).unwrap();
        assert_eq!(format!("{:?}", ops(&ir)), format!("{:?}", ops(&inline)));
        assert!(matches!(output_op(&ir), Operator::Zscore));
        assert!(ops(&ir)
            .iter()
            .any(|op| matches!(op, Operator::Ret { periods: 60 })));
    }

    #[test]
    fn macro_default_applies_when_argument_omitted() {
        let ir = compile(&program(MACRO, "  emit momentum_signal(prices)")).unwrap();
        assert!(ops(&ir)
            .iter()
            .any(|op| matches!(op, Operator::Ret { periods: 20 })));
    }

    #[test]
    fn macro_takes_keywords_params_and_signal_locals() {
        let ir = compile(&program(
            MACRO,
            "  emit momentum_signal(prices, lookback=lb)",
        ))
        .unwrap();
        assert!(ops(&ir)
            .iter()
            .any(|op| matches!(op, Operator::Ret { periods: 30 })));

        let ir = compile(&program(
            MACRO,
            "  w = 7\n  x = momentum_signal(px=prices, lookback=w + 1)\n  emit x",
        ))
        .unwrap();
        assert!(ops(&ir)
            .iter()
            .any(|op| matches!(op, Operator::Ret { periods: 8 })));
    }

    #[test]
    fn macro_locals_do_not_leak_or_capture() {
        // `r` inside the macro is local: the caller's `r` is unchanged and
        // the macro's `r` is not visible afterwards.
        let ir = compile(&program(
            MACRO,
            "  r = prices * 2\n  m = momentum_signal(r, 5)\n  emit r",
        ))
        .unwrap();
        assert!(matches!(output_op(&ir), Operator::Mul));

        let e = err(&program(
            MACRO,
            "  m = momentum_signal(prices)\n  emit normalized",
        ));
        assert!(e.contains("Undefined identifier: 'normalized'"), "{}", e);
    }

    #[test]
    fn macros_compose_with_macros_and_functions() {
        let defs = "macro clean(x: expr, p: number = 0.01):
  emit winsor(zscore(x), p=p)

macro vol_adj(x: expr, window: number = 60):
  let vol = rolling_std(ret(x, 1), window)
  emit clean(x / vol)

fn double(x):
  x * 2

";
        let ir = compile(&program(defs, "  emit double(vol_adj(prices, 10))")).unwrap();
        let inline = compile(&program(
            "",
            "  emit winsor(zscore(prices / rolling_std(ret(prices, 1), 10)), p=0.01) * 2",
        ))
        .unwrap();
        assert_eq!(format!("{:?}", ops(&ir)), format!("{:?}", ops(&inline)));
    }

    #[test]
    fn macro_ident_and_string_params() {
        let defs = "macro scaled(col: ident, k: number = 3, label: string = \"x\"):
  emit col * k

";
        let ir = compile(&program(defs, "  emit scaled(prices)")).unwrap();
        assert!(matches!(output_op(&ir), Operator::Mul));

        let e = err(&program(defs, "  emit scaled(ret(prices, 1))"));
        assert!(
            e.contains("macro 'scaled': parameter 'col' expects a plain name"),
            "{}",
            e
        );

        let e = err(&program(defs, "  emit scaled(prices, label=5)"));
        assert!(
            e.contains("macro 'scaled': parameter 'label' expects a string"),
            "{}",
            e
        );
    }

    #[test]
    fn macro_wrong_argument_type_names_macro_and_parameter() {
        let e = err(&program(MACRO, "  emit momentum_signal(prices, prices)"));
        assert!(
            e.contains("macro 'momentum_signal': parameter 'lookback' expects a number"),
            "{}",
            e
        );
        let e = err(&program(MACRO, "  emit momentum_signal(\"prices\")"));
        assert!(
            e.contains("macro 'momentum_signal': parameter 'px' expects an expression"),
            "{}",
            e
        );
    }

    #[test]
    fn macro_argument_errors() {
        let e = err(&program(MACRO, "  emit momentum_signal(lookback=5)"));
        assert!(e.contains("missing argument 'px'"), "{}", e);
        let e = err(&program(MACRO, "  emit momentum_signal(prices, 5, 6)"));
        assert!(
            e.contains("too many arguments to macro 'momentum_signal'"),
            "{}",
            e
        );
        let e = err(&program(MACRO, "  emit momentum_signal(prices, window=5)"));
        assert!(e.contains("unknown keyword 'window' for macro"), "{}", e);
        let e = err(&program(
            MACRO,
            "  emit momentum_signal(prices, 5, lookback=6)",
        ));
        assert!(e.contains("'lookback' is given more than once"), "{}", e);
    }

    #[test]
    fn macro_body_errors() {
        let e = err(&program(
            "macro bad(x: expr):\n  emit x\n  let y = x\n\n",
            "  emit bad(prices)",
        ));
        assert!(e.contains("`emit` must be its last statement"), "{}", e);

        let e = err(&program(
            "macro nothing(x: expr):\n  let y = x\n\n",
            "  emit nothing(prices)",
        ));
        assert!(e.contains("macro 'nothing' has no `emit`"), "{}", e);

        let e = err(&program(
            "macro rec(x: expr):\n  emit rec(x)\n\n",
            "  emit rec(prices)",
        ));
        assert!(e.contains("macro 'rec' calls itself"), "{}", e);

        let e = err(&program(
            "macro typo(x: expr):\n  emit zscore(y)\n\n",
            "  emit typo(prices)",
        ));
        assert!(e.contains("in macro 'typo'"), "{}", e);
    }

    #[test]
    fn macro_look_ahead_is_still_caught() {
        let e = err(&program(MACRO, "  emit momentum_signal(prices, -5)"));
        assert!(e.contains("look-ahead bias"), "{}", e);
    }
}
