use std::{fs, path::Path};

#[test]
fn the_generated_files_are_up_to_date() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    for (path, content) in dorure_design::outputs(&root.join("design")).unwrap() {
        // Not assert_eq, which would print both files.
        assert!(
            fs::read_to_string(root.join(&path)).is_ok_and(|current| current == content),
            "{} is out of date. Run `cargo run -p dorure-design` and commit the result.",
            path.display()
        );
    }
}
