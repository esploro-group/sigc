//! Reusable MCP prompts for honest strategy research, review, and reporting.
//!
//! Prompt text lives in `crates/sig_mcp/prompts/*.md` so it can be reviewed as
//! prose and embedded at compile time with `include_str!`.

use rmcp::model::{
    GetPromptRequestParams, GetPromptResult, JsonObject, Prompt, PromptArgument, PromptMessage,
    Role,
};
use rmcp::ErrorData as McpError;

const RESEARCH_STRATEGY: &str = include_str!("../prompts/research_strategy.md");
const REVIEW_STRATEGY: &str = include_str!("../prompts/review_strategy.md");
const EXPLAIN_RESULT: &str = include_str!("../prompts/explain_result.md");

const RESEARCH_DESC: &str = "Research a trading signal idea inside a counted sigc session with a \
sealed holdout and deflated Sharpe reporting.";
const REVIEW_DESC: &str = "Review a .sig strategy file for look-ahead bias, unsupported portfolio \
features, tuned settings, and session discipline.";
const EXPLAIN_DESC: &str = "Summarise a sigc session report in plain language with trial count, \
deflated Sharpe ratio, holdout result, and caveats.";

/// Return the prompt catalogue exposed by `prompts/list`.
pub fn list() -> Vec<Prompt> {
    vec![
        Prompt::new(
            "research_strategy",
            Some(RESEARCH_DESC),
            Some(vec![
                PromptArgument::new("idea")
                    .with_description("Short description of the trading signal hypothesis to test.")
                    .with_required(true),
                PromptArgument::new("dataset")
                    .with_description(
                        "Dataset to pass to run_backtest: \"sample\" (default) or \"declared\".",
                    )
                    .with_required(false),
                PromptArgument::new("holdout_start")
                    .with_description(
                        "First sealed holdout date (YYYY-MM-DD), e.g. \"2024-04-01\" for sample.",
                    )
                    .with_required(true),
            ]),
        ),
        Prompt::new(
            "review_strategy",
            Some(REVIEW_DESC),
            Some(vec![PromptArgument::new("path")
                .with_description("Path to the .sig strategy file to review.")
                .with_required(true)]),
        ),
        Prompt::new(
            "explain_result",
            Some(EXPLAIN_DESC),
            Some(vec![PromptArgument::new("session_id")
                .with_description("Session id returned by start_session / list_sessions.")
                .with_required(true)]),
        ),
    ]
}

fn required_arg(args: Option<&JsonObject>, prompt: &str, name: &str) -> Result<String, McpError> {
    let val = args
        .and_then(|m| m.get(name))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    val.map(str::to_string).ok_or_else(|| {
        McpError::invalid_params(
            format!("prompt '{prompt}' requires non-empty argument '{name}'"),
            None,
        )
    })
}

fn optional_arg(args: Option<&JsonObject>, name: &str, default: &str) -> String {
    args.and_then(|m| m.get(name))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}

/// Render a prompt for `prompts/get` with argument validation and substitution.
pub fn get(req: &GetPromptRequestParams) -> Result<GetPromptResult, McpError> {
    let args = req.arguments.as_ref();
    let (description, text) = match req.name.as_str() {
        "research_strategy" => {
            let idea = required_arg(args, "research_strategy", "idea")?;
            let dataset = optional_arg(args, "dataset", "sample");
            let holdout_start = required_arg(args, "research_strategy", "holdout_start")?;
            let rendered = RESEARCH_STRATEGY
                .replace("{idea}", &idea)
                .replace("{dataset}", &dataset)
                .replace("{holdout_start}", &holdout_start);
            (RESEARCH_DESC, rendered)
        }
        "review_strategy" => {
            let path = required_arg(args, "review_strategy", "path")?;
            let rendered = REVIEW_STRATEGY.replace("{path}", &path);
            (REVIEW_DESC, rendered)
        }
        "explain_result" => {
            let session_id = required_arg(args, "explain_result", "session_id")?;
            let rendered = EXPLAIN_RESULT.replace("{session_id}", &session_id);
            (EXPLAIN_DESC, rendered)
        }
        other => {
            return Err(McpError::invalid_params(
                format!("unknown prompt '{other}'"),
                None,
            ));
        }
    };
    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
            .with_description(description),
    )
}
