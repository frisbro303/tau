use super::*;

#[test]
fn a_double_click_takes_the_word_or_run_there() {
    let text = "fix my_file.rs  né";
    let at = |at| &text[crate::ui::word_at(text, at)];
    assert_eq!((at(0), at(3), at(5)), ("fix", "fix", "my_file"));
    assert_eq!((at(11), at(12), at(15)), ("my_file", "rs", "  "));
    assert_eq!((at(text.len()), crate::ui::word_at("", 0)), ("né", 0..0));
}

#[test]
fn long_pastes_show_as_markers_and_are_sent_whole() {
    assert_eq!(long("one\ntwo\nthree"), None, "a few lines go in as they are");
    let code = (1..=33).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    assert_eq!(long(&code).as_deref(), Some("33 lines"));
    assert_eq!(long(&"x".repeat(1240)).as_deref(), Some("1240 chars"));
    let pastes = vec![("[pasted 33 lines]".to_string(), code.clone())];
    assert_eq!(expand("look at [pasted 33 lines] please", &pastes), format!("look at {code} please"));
}
