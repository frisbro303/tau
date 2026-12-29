use gpui::point;

use super::glyphs::*;
use super::*;
use crate::typeset::{Glyph, Link};

fn g(x: f32, line: u32, text: &str) -> Glyph {
    Glyph { x, y: line as f32 * 20., w: 8., h: 16., text: text.into(), line }
}

#[test]
fn a_word_in_linked_code_is_found_with_its_line_and_column() {
    let glyphs: Vec<Glyph> = "    let foo = 1;".chars().enumerate().map(|(i, c)| g(10. + i as f32 * 8., 1, &c.to_string())).collect();
    let link = Link { x: 10., y: 20., w: 200., h: 20., url: "tau-code:42:/p/a.rs".into() };
    let (target, (x, _, w, _)) = code_word(&glyphs, std::slice::from_ref(&link), point(10. + 9.5 * 8., 25.)).unwrap();
    let link_of = |url: &str| crate::hover::Target::Asked(tau_protocol::Peek::Link { url: url.into(), word: "foo".into(), column: 8 });
    assert_eq!(target, link_of("tau-code:42:/p/a.rs"));
    assert_eq!((x, w), (10. + 8. * 8., 24.));
    assert!(code_word(&glyphs, std::slice::from_ref(&link), point(10. + 12.5 * 8., 25.)).is_none(), "not on a word");
    assert!(code_word(&glyphs, &[Link { url: "https://x".into(), ..link.clone() }], point(10. + 9.5 * 8., 25.)).is_none());
    let (target, _) = code_word(&glyphs, &[Link { url: "tau-word:rust".into(), ..link }], point(10. + 9.5 * 8., 25.)).unwrap();
    assert_eq!(target, link_of("tau-word:rust"));
}

#[test]
fn places_words_and_text() {
    let glyphs: Vec<Glyph> = vec![g(0., 1, "a"), g(8., 1, "b"), g(16., 1, " "), g(24., 1, "c"), g(0., 2, "d"), g(8., 2, "e"), g(40., 2, "f")];
    assert_eq!(place(&glyphs, point(9., 25.)), 1, "nearer the start of b than its end");
    assert_eq!(place(&glyphs, point(100., 22.)), 4, "past the end of the first line");
    assert_eq!(word(&glyphs, 1), (0, 2));
    assert_eq!(line(&glyphs, 5), (4, 7));
    assert_eq!(text_of(&glyphs), "ab c\nde f", "a line break between lines, a space at a gap");
}

#[test]
fn a_click_is_its_own_blocks_whichever_hears_it_first() {
    let at = point(px(5.), px(5.));
    let mut s = State { anchor: Some((10, 1)), head: (10, 1), dragging: true, down_at: Some(at), ..State::default() };
    assert_eq!(s.release(20, at), (false, false, false), "a later block hears it first");
    assert_eq!(s.release(10, at), (true, false, false), "and it's still a click where it was made");
}

#[test]
fn a_selection_runs_from_block_to_block() {
    let block = |text: &str| Arc::new(text.chars().enumerate().map(|(i, c)| g(i as f32 * 8., 1, &c.to_string())).collect::<Vec<_>>());
    let mut s = State::default();
    for (id, text) in [(10, "first"), (11, "second"), (20, "third")] {
        s.glyphs.insert(id, block(text));
    }
    s.anchor = Some((10, 2));
    s.head = (20, 3);
    assert_eq!(s.chosen(11, 6), Some((0, 6)), "a block between is all selected");
    assert_eq!(s.selected().as_deref(), Some("rst\n\nsecond\n\nthi"));
    s.head = (10, 0);
    assert_eq!(s.selected().as_deref(), Some("fi"), "backwards, the same");
}

#[test]
fn shift_pressed_and_let_go_alone_is_a_tap() {
    let none = gpui::Modifiers::none();
    let shift = gpui::Modifiers { shift: true, ..none };
    let both = gpui::Modifiers { shift: true, platform: true, ..none };
    let (starts, _) = tap(none, false, shift);
    assert!(starts);
    assert_eq!(tap(shift, starts, none), (false, true));
    assert_eq!(tap(shift, false, none), (false, false), "a key was typed while it was held");
    let (starts, _) = tap(gpui::Modifiers { platform: true, ..none }, false, both);
    assert!(!starts);
    assert_eq!(tap(both, false, shift), (false, false), "⌘ let go first");
    assert_eq!(tap(shift, false, none), (false, false));
}
