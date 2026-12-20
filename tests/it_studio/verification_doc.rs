//! docs/verification.md names its tests as `tests/<file>.rs::<name>`; every one of them must exist, so the report cannot
//! drift from the suite.
use std::path::Path;

/// Every `tests/x.rs::name` in `doc`, in order.
fn named_tests(doc: &str) -> Vec<(String, String)> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = vec![];
    let mut rest = doc;
    while let Some(i) = rest.find("tests/") {
        rest = &rest[i + "tests/".len()..];
        let file: String = rest.chars().take_while(|&c| ident(c) || c == '.').collect();
        let after = &rest[file.len()..];
        if let (true, Some(tail)) = (file.ends_with(".rs"), after.strip_prefix("::")) {
            out.push((file, tail.chars().take_while(|&c| ident(c)).collect()));
        }
    }
    out
}

#[test]
fn every_test_the_report_names_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = std::fs::read_to_string(root.join("docs/verification.md")).unwrap();
    let named = named_tests(&doc);
    assert!(named.len() > 60, "only {} names found", named.len());
    // Every inventory calculation, by its own name, appears in the report's coverage table.
    let inv = std::fs::read_to_string(
        root.join("docs/superpowers/specs/2026-11-28-verification-inventory.md"),
    )
    .unwrap();
    let names: Vec<&str> = inv
        .lines()
        .filter(|l| l.starts_with("| ") && !l.starts_with("| Calculation"))
        .map(|l| l[2..].split(" | ").next().unwrap().trim())
        .collect();
    assert_eq!(names.len(), 71, "inventory row count changed");
    for n in names {
        assert!(
            doc.contains(&format!("| {n} | ")),
            "inventory calculation missing from the report: {n}"
        );
    }
    for (file, name) in named {
        let src = std::fs::read_to_string(root.join("tests").join(&file))
            .unwrap_or_else(|_| panic!("tests/{file} does not exist"));
        // A test, not a helper or a comment: `#[test]` sits in the attribute lines just above `fn name(`.
        // (Manual `#[ignore = "manual: make ..."]` tests count; the report labels them manual.)
        let lines: Vec<&str> = src.lines().map(str::trim).collect();
        let at = lines
            .iter()
            .position(|l| l.starts_with(&format!("fn {name}(")));
        let live = at.is_some_and(|i| {
            lines[..i]
                .iter()
                .rev()
                .take_while(|l| l.starts_with("#["))
                .any(|l| *l == "#[test]")
        });
        assert!(live, "tests/{file} has no #[test] fn {name}");
    }
}

#[test]
fn the_name_scanner_reads_the_forms_the_report_uses() {
    let got =
        named_tests("a `tests/x.rs::one` b tests/y.rs::two_2, tests/z.rs alone, tests/w.rs:: ");
    assert_eq!(
        got,
        vec![
            ("x.rs".to_string(), "one".to_string()),
            ("y.rs".to_string(), "two_2".to_string()),
            ("w.rs".to_string(), String::new()),
        ]
    );
}
