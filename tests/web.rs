//! Saving web pages: each page in tests/web/pages must give the reading text
//! and the saved note in tests/web/expected, byte for byte.

use dgx_core::web;
use std::fs;
use std::path::{Path, PathBuf};

fn web_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/web")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Where two texts first differ, shown with their control marks.
fn first_difference(expected: &str, actual: &str) -> String {
    let at = expected.chars().zip(actual.chars()).take_while(|(a, b)| a == b).count();
    let show = |s: &str| s.chars().skip(at.saturating_sub(80)).take(160).collect::<String>().escape_debug().to_string();
    format!("at char {at}:\n  expected: {}\n  got:      {}", show(expected), show(actual))
}

#[test]
fn web_cases() {
    let dir = web_dir();
    let mut names: Vec<String> = fs::read_dir(dir.join("pages"))
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".html").map(str::to_string))
        .collect();
    names.sort();
    assert!(names.len() >= 6);
    let mut failures = Vec::new();
    for name in &names {
        let html = String::from_utf8_lossy(&fs::read(dir.join(format!("pages/{name}.html"))).unwrap()).into_owned();
        let url = fs::read_to_string(dir.join(format!("pages/{name}.url"))).unwrap().trim().to_string();
        let expected_text = fs::read_to_string(dir.join(format!("expected/{name}.text"))).unwrap();
        let text = web::html_text(&html, &url);
        if text != expected_text {
            failures.push(format!("{name}: text differs {}", first_difference(&expected_text, &text)));
            continue;
        }
        let expected_file = dir.join(format!("expected/{name}.file"));
        let work = std::env::temp_dir().join(format!("dgx-web-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        copy_dir(&dir.join("root"), &work);
        match (expected_file.exists(), web::save_html(&work, &html, &url, "2026-12-19")) {
            (false, Err(_)) => {}
            (false, Ok(p)) => failures.push(format!("{name}: saved {} but nothing should be", p.display())),
            (true, Err(e)) => failures.push(format!("{name}: not saved: {e}")),
            (true, Ok(path)) => {
                let want_name = fs::read_to_string(&expected_file).unwrap();
                let got_name = path.file_name().unwrap().to_string_lossy().into_owned();
                let want = fs::read_to_string(dir.join(format!("expected/{name}.dgx"))).unwrap();
                let got = fs::read_to_string(&path).unwrap();
                if got_name != want_name {
                    failures.push(format!("{name}: saved as {got_name}, expected {want_name}"));
                } else if got != want {
                    failures.push(format!("{name}: saved page differs {}", first_difference(&want, &got)));
                }
            }
        }
        let _ = fs::remove_dir_all(&work);
    }
    assert!(failures.is_empty(), "{} of {} pages:\n{}", failures.len(), names.len(), failures.join("\n\n"));
}
