//! `sigc run --weights-out FILE` writes the long-format weights table
//! (date, asset, signal, weight, provenance), one row per bar and asset (issue #123).

use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn weights_out_writes_one_row_per_bar_and_asset() {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("weights-out-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv_path = dir.join("weights.csv");
    let _ = std::fs::remove_file(&csv_path);
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_sigc"))
        .current_dir(repo_root())
        .env("NO_COLOR", "1")
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .arg("run")
        .arg("examples/quickstart.sig")
        .arg("--weights-out")
        .arg(&csv_path)
        .output()
        .expect("failed to start sigc");
    assert!(
        output.status.success(),
        "sigc run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = std::fs::read_to_string(&csv_path).expect("weights file written");
    let mut lines = text.lines();
    assert_eq!(lines.next().unwrap(), "date,asset,signal,weight,provenance");

    let mut dates = HashSet::new();
    let mut assets = HashSet::new();
    let mut provenance: Option<String> = None;
    let mut rows = 0usize;
    for line in lines {
        let cols: Vec<&str> = line.split(',').collect();
        assert_eq!(cols.len(), 5, "row should have five columns: {line}");
        assert!(
            !cols[4].is_empty(),
            "row should carry a provenance hash: {line}"
        );
        match &provenance {
            None => provenance = Some(cols[4].to_string()),
            Some(first) => assert_eq!(first, cols[4], "provenance should be the same on every row"),
        }
        dates.insert(cols[0].to_string());
        assets.insert(cols[1].to_string());
        rows += 1;
    }
    assert!(rows > 0);
    assert!(
        provenance.is_some(),
        "the file should have at least one row"
    );
    assert_eq!(rows, dates.len() * assets.len());
}
