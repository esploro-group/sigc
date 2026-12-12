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
