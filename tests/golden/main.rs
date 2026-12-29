//! Runs the golden cases (support.rs says what they are).

mod support;

use support::{self as golden, Outcome};

#[test]
fn golden_cases() {
    let dir = golden::cases_dir();
    let names = golden::case_names(&dir);
    assert!(!names.is_empty(), "no golden cases in {}", dir.display());
    let mut failures = Vec::new();
    for name in names {
        match golden::run_case(&dir, &name) {
            Outcome::Pass => {}
            Outcome::Fail(why) => failures.push(format!("{name}:\n{why}")),
            Outcome::Error(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(failures.is_empty(), "{} golden case(s) failed:\n{}", failures.len(), failures.join("\n"));
}

/// The cases themselves are sound: each has an input, an expected result
/// and at least one operation.
#[test]
fn cases_are_well_formed() {
    let dir = golden::cases_dir();
    let names = golden::case_names(&dir);
    assert!(names.len() >= 20, "expected the golden cases, found {}", names.len());
    for name in names {
        let case = dir.join(&name);
        assert!(case.join("input").is_dir(), "{name}: no input/");
        assert!(case.join("expected").is_dir(), "{name}: no expected/");
        let ops = std::fs::read_to_string(case.join("case.txt")).unwrap();
        assert!(ops.lines().count() >= 2, "{name}: no operation in case.txt");
        for line in ops.lines() {
            if let Err(e) = golden::parse_op_line(line) {
                panic!("{name}: {e}");
            }
        }
    }
}

/// Cases where nothing changes: preparing a note twice.
const NO_CHANGE: [&str; 1] = ["prepare-today-twice"];

/// The comparison itself: the expected result passes, and the untouched input
/// fails, except in NO_CHANGE cases, so a pass means something.
#[test]
fn comparison_tells_results_apart() {
    let dir = golden::cases_dir();
    for name in golden::case_names(&dir) {
        let case = dir.join(&name);
        let (input, expected) = (case.join("input"), case.join("expected"));
        assert!(
            matches!(golden::compare(&input, &expected, &expected).unwrap(), Outcome::Pass),
            "{name}: expected/ doesn't match itself"
        );
        let untouched = golden::compare(&input, &expected, &input).unwrap();
        if NO_CHANGE.contains(&name.as_str()) {
            assert!(matches!(untouched, Outcome::Pass), "{name}: something changed");
        } else {
            assert!(matches!(untouched, Outcome::Fail(_)), "{name}: the untouched input passes");
        }
    }
}
