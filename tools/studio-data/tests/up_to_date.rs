//! Checks that the committed `studio/src/generated/*.json` match the profiles and the scaffold.
//!
//! Locks in that a profile or `new` change is never committed without
//! regenerating Studio's data: the same check as `cargo run -p studio-data -- --check`.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root not found")
}

#[test]
fn committed_outputs_match_sources() {
    let root = repo_root();
    for o in studio_data::outputs(&root).expect("generation failed") {
        let on_disk = std::fs::read_to_string(&o.path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", o.path.display()));
        assert_eq!(
            on_disk,
            o.contents,
            "{} is out of date; run `cargo run -p studio-data`",
            o.path.display()
        );
    }
}
