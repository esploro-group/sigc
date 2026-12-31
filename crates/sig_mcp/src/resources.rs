//! Read-only MCP resources exposing reference docs, agent guidance, bundled
//! strategy examples, and research session ledgers.
//!
//! Resources never write to disk or mutate a session ledger. Session URIs are
//! validated with strict identifier rules and canonical directory containment
//! so crafted URIs (`..`, absolute paths, separators, percent-escapes) cannot
//! reach outside the server's ledger directory.

use rmcp::model::{
    ListResourceTemplatesResult, ListResourcesResult, ReadResourceResult, Resource,
    ResourceContents, ResourceTemplate,
};
use rmcp::ErrorData as McpError;

use crate::core;
use crate::library_index::STRATEGIES;
use crate::reference;
use crate::session::Ledger;

pub const AGENTS_GUIDE: &str = include_str!("../assets/llms.txt");

pub const URI_LANGUAGE_REF: &str = "sigc://reference/language";
pub const URI_OPERATORS_REF: &str = "sigc://reference/operators";
pub const URI_AGENTS_GUIDE: &str = "sigc://guide/agents";

/// Return all static and current session resources for `resources/list`.
pub fn list(ledger: &Ledger) -> Result<ListResourcesResult, McpError> {
    let mut items = Vec::with_capacity(3 + STRATEGIES.len());

    items.push(
        Resource::new(URI_LANGUAGE_REF, "language_reference")
            .with_title("sigc Language Reference")
            .with_description(
                "sigc DSL grammar, blocks, macros, functions, and operators (Markdown).",
            )
            .with_mime_type("text/markdown")
            .with_size(core::LANGUAGE_REFERENCE.len() as u64),
    );
    items.push(
        Resource::new(URI_OPERATORS_REF, "operators_table")
            .with_title("sigc Operator Table")
            .with_description("Every documented sigc operator grouped by category (Markdown).")
            .with_mime_type("text/markdown")
            .with_size(reference::OPERATORS_TABLE_MD.len() as u64),
    );
    items.push(
        Resource::new(URI_AGENTS_GUIDE, "agent_guide")
            .with_title("sigc Agent Guide")
            .with_description("Concise guide for AI assistants working with sigc (llms.txt).")
            .with_mime_type("text/markdown")
            .with_size(AGENTS_GUIDE.len() as u64),
    );

    for &(category, name, src) in STRATEGIES {
        let uri = format!("sigc://examples/{category}/{name}");
        let body_len = example_text(category, name, src).len() as u64;
        items.push(
            Resource::new(uri, format!("{category}/{name}"))
                .with_description(format!("Bundled example strategy ({category}): {name}.sig"))
                .with_mime_type("text/plain")
                .with_size(body_len),
        );
    }

    // List only valid sessions stored inside this server's ledger directory.
    let sessions = ledger
        .list()
        .map_err(|e| McpError::internal_error(e, None))?;
    for s in sessions.sessions {
        let id = &s.session_id;
        let label = s.name.as_deref().unwrap_or(id.as_str());
        items.push(
            Resource::new(format!("sigc://sessions/{id}"), format!("session:{id}"))
                .with_description(format!(
                    "Read-only JSON Lines ledger for research session '{label}' ({} trials, holdout: {}).",
                    s.trials, s.holdout_state
                ))
                .with_mime_type("application/x-ndjson"),
        );
        items.push(
            Resource::new(
                format!("sigc://sessions/{id}/report"),
                format!("session:{id}:report"),
            )
            .with_description(format!(
                "Read-only JSON summary report for research session '{label}'."
            ))
            .with_mime_type("application/json"),
        );
    }

    Ok(ListResourcesResult::with_all_items(items))
}

/// Return URI templates for parameterised resources.
pub fn list_templates() -> ListResourceTemplatesResult {
    ListResourceTemplatesResult::with_all_items(vec![
        ResourceTemplate::new("sigc://examples/{category}/{name}", "example_strategy")
            .with_description("Source of a bundled example strategy (.sig).")
            .with_mime_type("text/plain"),
        ResourceTemplate::new("sigc://sessions/{session_id}", "session_ledger")
            .with_description("Read-only JSON Lines ledger of a research session.")
            .with_mime_type("application/x-ndjson"),
        ResourceTemplate::new("sigc://sessions/{session_id}/report", "session_report")
            .with_description("Read-only summary report (JSON) for a research session.")
            .with_mime_type("application/json"),
    ])
}

/// Match `get_example` tool output byte-for-byte.
fn example_text(category: &str, name: &str, src: &str) -> String {
    format!("// strategies/{category}/{name}.sig\n{src}")
}

/// Read one resource by exact `sigc://` URI. Strictly read-only.
pub fn read(ledger: &Ledger, uri: &str) -> Result<ReadResourceResult, McpError> {
    let contents = match uri {
        URI_LANGUAGE_REF => {
            ResourceContents::text(core::LANGUAGE_REFERENCE, uri).with_mime_type("text/markdown")
        }
        URI_OPERATORS_REF => ResourceContents::text(reference::OPERATORS_TABLE_MD, uri)
            .with_mime_type("text/markdown"),
        URI_AGENTS_GUIDE => {
            ResourceContents::text(AGENTS_GUIDE, uri).with_mime_type("text/markdown")
        }
        _ if uri.starts_with("sigc://examples/") => read_example(uri)?,
        _ if uri.starts_with("sigc://sessions/") => read_session(ledger, uri)?,
        _ => {
            return Err(McpError::resource_not_found(
                format!("unknown resource '{uri}'"),
                None,
            ))
        }
    };
    Ok(ReadResourceResult::new(vec![contents]))
}

fn read_example(uri: &str) -> Result<ResourceContents, McpError> {
    let rest = uri
        .strip_prefix("sigc://examples/")
        .ok_or_else(|| McpError::resource_not_found(format!("unknown resource '{uri}'"), None))?;
    let mut parts = rest.split('/');
    let (Some(category), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(McpError::resource_not_found(
            format!("unknown example resource '{uri}'"),
            None,
        ));
    };
    for &(c, n, src) in STRATEGIES {
        if c == category && n == name {
            return Ok(
                ResourceContents::text(example_text(c, n, src), uri).with_mime_type("text/plain")
            );
        }
    }
    Err(McpError::resource_not_found(
        format!("unknown example resource '{uri}'"),
        None,
    ))
}

fn read_session(ledger: &Ledger, uri: &str) -> Result<ResourceContents, McpError> {
    let rest = uri
        .strip_prefix("sigc://sessions/")
        .ok_or_else(|| McpError::resource_not_found(format!("unknown resource '{uri}'"), None))?;
    let (id, is_report) = match rest.strip_suffix("/report") {
        Some(id) => (id, true),
        None => (rest, false),
    };
    if !Ledger::is_valid_session_id(id) {
        return Err(McpError::invalid_params(
            format!("invalid session resource URI '{uri}'"),
            None,
        ));
    }
    if is_report {
        let report = ledger
            .report(id)
            .map_err(|e| McpError::resource_not_found(e, None))?;
        let text = serde_json::to_string_pretty(&report)
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(ResourceContents::text(text, uri).with_mime_type("application/json"))
    } else {
        let raw = ledger
            .read_jsonl(id)
            .map_err(|e| McpError::resource_not_found(e, None))?;
        Ok(ResourceContents::text(raw, uri).with_mime_type("application/x-ndjson"))
    }
}
