use crate::languages::*;
use crate::servers::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[test]
fn the_word_nearest_the_column_is_asked_about() {
    assert_eq!(nearest("let x = foo(foo_bar, foo);", "foo", 22), 21);
    assert_eq!(nearest("let x = foo(foo_bar, foo);", "foo", 3), 8);
    assert_eq!(nearest("    é.len()", "len", 0), 6);
    assert_eq!(utf16_column("𝓍 = y", 4), 5);
    assert_eq!(nearest("abc", "zzz", 2), 2);
}

#[test]
fn hovers_come_as_markdown_whatever_their_shape() {
    let markdown = |contents| markdown(&serde_json::from_value(contents).unwrap());
    assert_eq!(markdown(json!({ "kind": "markdown", "value": " ```rust\nfn f()\n``` " })).as_deref(), Some("```rust\nfn f()\n```"));
    assert_eq!(markdown(json!([{ "language": "c", "value": "int x" }, "an x"])).as_deref(), Some("```c\nint x\n```\n\nan x"));
    assert_eq!(markdown(json!("")), None);
    assert_eq!(uri(Path::new("/a b/ç.rs")), "file:///a%20b/%C3%A7.rs");
    assert_eq!(path_of("file:///a%20b/%C3%A7.rs"), Some(PathBuf::from("/a b/ç.rs")));
}

#[test]
fn a_word_moved_since_is_found_on_a_line_near() {
    let lines = ["fn a() {}", "", "fn b() { a() }", "let a_b = 1;"];
    assert_eq!(line_with(&lines, 0, "b"), Some(2));
    assert_eq!(line_with(&lines, 3, "a"), Some(2));
    assert_eq!(line_with(&lines, 9, "zzz"), Some(3));
    assert_eq!(language_named("Rust").map(|l| l.id), Some("rust"));
    assert_eq!(language_named("py").map(|l| l.id), Some("python"));
}

#[test]
#[ignore]
fn rust_analyzer_says_what_a_function_is() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/servers.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let line = text.lines().position(|line| line.contains("let character = utf16_column")).unwrap() + 1;
    let servers = Servers::new(|_, _, _| {});
    let mut said = None;
    for _ in 0..30 {
        said = servers.hover(&file, line, 24, "utf16_column", false).unwrap().map(|said| said.markdown);
        if said.as_deref().is_some_and(|said| said.contains("fn utf16_column")) {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    assert!(said.unwrap().contains("fn utf16_column(line: &str, chars: usize) -> usize"));
    let mut found = None;
    for _ in 0..30 {
        found = servers
            .hover_symbol("language_named", Some("rust"), std::slice::from_ref(&file))
            .unwrap()
            .filter(|found| found.settled)
            .map(|found| found.markdown);
        if found.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    assert!(found.unwrap().contains("fn language_named(lang: &str)"));
}
