//! The MCP server embeds copies of repo files (a published crate cannot
//! include files outside its own directory). Fail loudly if they drift; fix
//! with `scripts/sync-mcp-assets.sh`.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn same(asset: &str, canonical: &str) {
    let a = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(asset);
    let c = repo().join(canonical);
    if !c.exists() {
        // Building from a crates.io tarball: nothing to compare against.
        return;
    }
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        std::fs::read_to_string(&c).unwrap(),
        "{asset} is out of date; run scripts/sync-mcp-assets.sh"
    );
}

#[test]
fn assets_match_repo() {
    same("operators-table.md", "docs/reference/operators-table.md");
    same("language-reference.md", "docs/language-reference.md");
    same("sample_prices.csv", "docs/examples/data/sample_prices.csv");
    same("llms.txt", "llms.txt");

    let strategies = repo().join("strategies");
    if !strategies.exists() {
        return;
    }
    let mut on_disk = 0;
    for cat in std::fs::read_dir(&strategies).unwrap() {
        let cat = cat.unwrap().path();
        if !cat.is_dir() {
            continue;
        }
        for f in std::fs::read_dir(&cat).unwrap() {
            let f = f.unwrap().path();
            if f.extension().and_then(|e| e.to_str()) == Some("sig") {
                on_disk += 1;
                let rel = format!(
                    "strategies/{}/{}",
                    cat.file_name().unwrap().to_string_lossy(),
                    f.file_name().unwrap().to_string_lossy()
                );
                same(&rel, &rel);
            }
        }
    }
    assert_eq!(
        on_disk,
        sig_mcp::STRATEGIES.len(),
        "strategy added or removed; run scripts/sync-mcp-assets.sh"
    );
}

/// Every function or portfolio method the language reference names in a table
/// row must be known to the compiler: otherwise an agent that trusts the
/// reference writes code that does not compile.
#[test]
fn language_reference_operators_are_known() {
    let reference = include_str!("../assets/language-reference.md");
    let compiler = sig_compiler::Compiler::new();
    let prices = "data:\n  prices: load csv from \"docs/examples/data/sample_prices.csv\"\n\n";
    let mut checked = 0;
    for line in reference.lines() {
        let Some(rest) = line.strip_prefix("| `") else {
            continue;
        };
        let code = rest.split('`').next().unwrap_or_default();
        if let Some(method) = code.strip_prefix("<signal>.") {
            // A portfolio weighting method, e.g. `<signal>.long_short(top, bottom)`.
            let name: String = method
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            assert!(
                !name.is_empty(),
                "malformed method row in language-reference.md: `{code}`"
            );
            checked += 1;
            let src = format!(
                "{prices}signal s:\n  r = ret(prices, 1)\n  emit r\n\n\
                 portfolio p:\n  weights = rank(s).{name}(top=0.2, bottom=0.2)\n  \
                 backtest from 2020-01-01 to 2024-12-31\n"
            );
            if let Err(e) = compiler.compile(&src) {
                assert!(
                    !e.to_string().contains("the weighting method"),
                    "language reference names method `{name}`, which the compiler does not know: {e}"
                );
            }
            continue;
        }
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        if name.is_empty() || !rest[name.len()..].starts_with('(') {
            continue;
        }
        checked += 1;
        let src = format!("{prices}signal s:\n  r = {name}(prices, 1)\n  emit r\n");
        if let Err(e) = compiler.compile(&src) {
            assert!(
                !e.to_string().contains("Unknown function"),
                "language reference names `{name}`, which the compiler does not know: {e}"
            );
        }
    }
    assert!(
        checked > 0,
        "no operator rows found in language-reference.md"
    );
}
