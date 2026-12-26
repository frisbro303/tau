use tau_protocol::{Look, MarkStyle};

use super::*;

#[test]
fn a_change_is_told_as_the_least_range() {
    assert_eq!(difference("hello world", "hello brave world"), (6, 6, "brave "));
    assert_eq!(difference("abc", "ac"), (1, 2, ""));
    assert_eq!(difference("same", "same"), (4, 4, ""));
    assert_eq!(difference("aéb", "aèb"), (1, 3, "è"));
    assert_eq!(difference("", "new"), (0, 0, "new"));
}

#[test]
fn marks_hide_restyle_and_add_to_what_is_shown() {
    let theme = crate::theme::dark();
    let base = Base {
        font: gpui::font("Libertinus Serif"),
        mono: "Menlo".into(),
        color: theme.foreground,
        size: px(15.),
        line_height: px(24.),
        scale: 1.,
        space: px(4.),
        dpi: 1.,
    };
    let mark = |from, to, look| Mark { from, to, look };
    let big = Look::Style(MarkStyle { size: Some(30), bold: true, ..MarkStyle::default() });
    let ghost = Look::Show { text: " and more".into(), style: MarkStyle { color: Some(Color::Dim), ..MarkStyle::default() } };
    let text = "= Title\n*bold* word";
    let marks = [mark(0, 2, Look::Hide), mark(0, 7, big), mark(8, 9, Look::Hide), mark(13, 14, Look::Hide), mark(19, 19, ghost)];
    let plans = plan(text, &marks, None, &base, &theme);
    assert_eq!((plans[0].shown.as_ref(), plans[0].size, plans[0].line_height), ("Title", px(30.), px(48.)));
    assert_eq!(plans[1].shown.as_ref(), "bold word and more");
    assert_eq!(plans[1].runs.iter().map(|run| run.len).sum::<usize>(), plans[1].shown.len());
    let pieces = &plans[1].pieces;
    assert_eq!([8, 9, 13, 14, 19].map(|at| shown_at(pieces, at)), [0, 0, 4, 4, 9], "the cursor's before what's added at it");
    assert_eq!([0, 4, 9, 11, 18].map(|at| source_at(pieces, at)), [8, 13, 19, 19, 19]);
}

#[test]
fn a_line_break_shown_as_a_space_joins_its_lines() {
    let theme = crate::theme::dark();
    let base = Base {
        font: gpui::font("Libertinus Serif"),
        mono: "Menlo".into(),
        color: theme.foreground,
        size: px(15.),
        line_height: px(24.),
        scale: 1.,
        space: px(4.),
        dpi: 1.,
    };
    let text = "one\n  two\nthree";
    let space = Look::Show { text: " ".into(), style: MarkStyle::default() };
    let plans = plan(text, &[Mark { from: 3, to: 6, look: space }], None, &base, &theme);
    assert_eq!(plans.len(), 2);
    assert_eq!((plans[0].shown.as_ref(), plans[0].start, plans[0].end), ("one two", 0, 9));
    assert_eq!((plans[1].shown.as_ref(), plans[1].start), ("three", 10));
    assert_eq!([3, 6, 7].map(|at| shown_at(&plans[0].pieces, at)), [3, 4, 5]);
}

#[gpui::test]
fn typing_undoes_as_one_step_and_is_told(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(tau_protocol::Editor::default(), cx));
    let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let heard = told.clone();
    cx.update(|_, cx| cx.subscribe(&editor, move |_, event: &EditorEvent, _| heard.borrow_mut().push(event.clone())).detach());
    editor.update(cx, |e, cx| {
        e.set_text("one\ntwo", cx);
        e.move_to(3, cx);
        for c in [" ", "a", "b"] {
            e.type_in(c, cx);
        }
        assert_eq!(e.text(), "one ab\ntwo");
        e.type_in("\n", cx);
        e.travel(true, cx);
        e.travel(true, cx);
        assert_eq!(e.text(), "one\ntwo");
        e.travel(false, cx);
        assert_eq!(e.text(), "one ab\ntwo");
        e.edit(0, 3, "1", cx);
        assert_eq!((e.text(), e.selected.clone()), ("1 ab\ntwo", 4..4), "the cursor stays with its text");
    });
    cx.run_until_parked();
    let told = told.borrow();
    assert!(told.contains(&EditorEvent::Edited { from: 3, to: 3, text: " ".into() }));
    assert!(told.contains(&EditorEvent::Edited { from: 3, to: 6, text: String::new() }), "the undone typing, as one change");
    assert!(!told.iter().any(|e| matches!(e, EditorEvent::Edited { text, .. } if text == "1")), "its owner's edits aren't told back");
}
