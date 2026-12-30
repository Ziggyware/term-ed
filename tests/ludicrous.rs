//! Ludicrous AI L-01..L-20: every feature core runs end-to-end in a
//! temp workspace and returns a non-empty report without mutating
//! source files.

use std::path::PathBuf;

fn workspace() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "termed-ludicrous-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/main.rs"),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\nfn main() { println!(\"{}\", add(1, 2)); }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\n",
    )
    .unwrap();
    dir
}

#[test]
fn all_twenty_features_run_and_report() {
    let root = workspace();
    let active_path = root.join("src/main.rs");
    let active_text = std::fs::read_to_string(&active_path).unwrap();
    let inputs: [(&str, &str); 20] = [
        ("L-01", "add a settings page with tests"),
        ("L-02", "fast approach; safe approach"),
        ("L-03", ""),
        ("L-04", "auth slow"),
        ("L-05", ""),
        ("L-06", ""),
        ("L-07", "refactor auth $2"),
        ("L-08", "remember: deploys happen on Fridays"),
        ("L-09", "run tests then format then commit"),
        ("L-10", "add -> sum"),
        ("L-11", ""),
        ("L-12", ""),
        ("L-13", ""),
        ("L-14", ""),
        ("L-15", "add returns wrong result for large numbers"),
        ("L-16", "main"),
        ("L-17", "pub fn ad"),
        (
            "L-18",
            "We decided to ship Friday. Alice will write tests. It must pass CI.",
        ),
        ("L-19", ""),
        ("L-20", ""),
    ];
    for (id, input) in inputs {
        let rows = termed::ludicrous::run(
            id,
            &root,
            input,
            Some((active_path.as_path(), active_text.as_str())),
            true,
        );
        assert!(!rows.is_empty(), "{id} returned no rows");
        assert!(
            rows.iter().all(|(title, _)| !title.trim().is_empty()),
            "{id} returned an empty title row: {rows:?}"
        );
    }
    // Source files untouched; artifacts only under .termed/ludicrous.
    assert_eq!(
        std::fs::read_to_string(&active_path).unwrap(),
        active_text,
        "a ludicrous feature mutated the source file"
    );
    assert!(root.join(".termed/ludicrous/sovereignty.log").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unknown_feature_is_reported_not_panicked() {
    let root = workspace();
    let rows = termed::ludicrous::run("L-99", &root, "", None, false);
    assert!(rows[0].0.contains("Unknown"));
    let _ = std::fs::remove_dir_all(&root);
}
