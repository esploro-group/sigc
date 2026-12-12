//! Operator reference, parsed from the bundled copy of
//! `docs/reference/operators-table.md` so the MCP server and the docs site
//! never disagree.

use std::sync::OnceLock;

use serde::Serialize;

pub const OPERATORS_TABLE_MD: &str = include_str!("../assets/operators-table.md");

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Operator {
    pub name: String,
    pub category: String,
    pub syntax: String,
    pub description: String,
    pub example: String,
}

fn strip_code(cell: &str) -> String {
    cell.trim()
        .trim_matches('`')
        .replace("\\|", "|")
        .trim()
        .to_string()
}

/// Parse every `| op | syntax | description | example |` row that sits under a
/// `## Category` heading. Sections without a table (e.g. "Usage Examples")
/// contribute nothing.
pub fn parse(md: &str) -> Vec<Operator> {
    let mut out = Vec::new();
    let mut category = String::new();
    for line in md.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            category = h.trim().to_string();
            continue;
        }
        let t = line.trim();
        if !t.starts_with('|') || category.is_empty() {
            continue;
        }
        let cells: Vec<&str> = t.trim_matches('|').split(" | ").collect();
        if cells.len() < 3 {
            continue;
        }
        let first = cells[0].trim();
        if first.eq_ignore_ascii_case("operator")
            || first.starts_with("---")
            || first.chars().all(|c| c == '-' || c == ':')
        {
            continue;
        }
        out.push(Operator {
            name: strip_code(cells[0]),
            category: category.clone(),
            syntax: strip_code(cells.get(1).copied().unwrap_or("")),
            description: cells
                .get(2)
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            example: strip_code(cells.get(3).copied().unwrap_or("")),
        });
    }
    out
}

pub fn operators() -> &'static [Operator] {
    static OPS: OnceLock<Vec<Operator>> = OnceLock::new();
    OPS.get_or_init(|| parse(OPERATORS_TABLE_MD))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_rows() {
        let ops = operators();
        let abs = ops.iter().find(|o| o.name == "abs").expect("abs");
        assert_eq!(abs.category, "Arithmetic");
        assert_eq!(abs.syntax, "abs(x)");
        assert!(ops
            .iter()
            .any(|o| o.name == "zscore" && o.category == "Cross-Sectional"));
        assert!(ops
            .iter()
            .all(|o| !o.name.is_empty() && o.name != "Operator"));
    }
}
