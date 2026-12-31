use std::{fs, path::Path};

/// Cargo only warns when a crate does not opt in, and `-D warnings` does not turn
/// that warning into an error.
#[test]
fn every_crate_inherits_the_workspace_lints() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for entry in fs::read_dir(crates).unwrap() {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        // Skip stray entries such as .DS_Store.
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        assert!(
            text.contains("[lints]\nworkspace = true"),
            "{} must contain `[lints]` with `workspace = true`",
            manifest.display()
        );
    }
}
