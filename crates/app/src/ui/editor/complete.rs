//! What could be typed at the cursor, as the language server says: asked for as a word is typed
//! (or after `.` and `::`), narrowed as more of it is, shown under the word.

use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, anchored, deferred, div, point, px};
use tau_services::lsp::Completion;

use super::Editor;
use crate::theme::theme;

/// Rows shown at once.
const ROWS: usize = 10;

/// Most kept from what's found.
const MOST: usize = 60;

/// How long typing pauses before the server's asked.
const PAUSE: Duration = Duration::from_millis(90);

pub(super) struct Completing {
    /// Where the word being completed starts.
    pub start: usize,
    items: Vec<Completion>,
    pub shown: Vec<usize>,
    pub picked: usize,
    top: usize,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the word that ends at `at` starts.
pub(super) fn word_start(text: &str, at: usize) -> usize {
    text[..at].char_indices().rev().take_while(|(_, c)| ident(*c)).last().map_or(at, |(i, _)| i)
}

/// Which of `items` fit what's `typed`, best first: those it begins, then those with its
/// letters in order, each as the server ordered them.
pub(super) fn fitting(items: &[Completion], typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let mut begun = vec![];
    let mut rest = vec![];
    for (i, item) in items.iter().enumerate() {
        let filter = item.filter.to_lowercase();
        if filter.starts_with(&typed) {
            begun.push(i);
        } else {
            let mut letters = filter.chars();
            if typed.chars().all(|c| letters.any(|l| l == c)) {
                rest.push(i);
            }
        }
    }
    begun.extend(rest);
    begun.truncate(MOST);
    begun
}

impl Completing {
    fn new(start: usize, items: Vec<Completion>) -> Self {
        Self { start, items, shown: vec![], picked: 0, top: 0 }
    }

    /// Narrowed to what's `typed`: none left is closed.
    fn narrow(&mut self, typed: &str) -> bool {
        self.shown = fitting(&self.items, typed);
        self.shown.retain(|&i| self.items[i].insert != typed);
        (self.picked, self.top) = (0, 0);
        !self.shown.is_empty()
    }

    pub fn step(&mut self, by: isize) {
        let n = self.shown.len() as isize;
        self.picked = (self.picked as isize + by).rem_euclid(n) as usize;
        if self.picked < self.top {
            self.top = self.picked;
        } else if self.picked >= self.top + ROWS {
            self.top = self.picked + 1 - ROWS;
        }
    }

    fn chosen(&self) -> &Completion {
        &self.items[self.shown[self.picked]]
    }
}

impl Editor {
    /// After typing: what's shown narrowed, or the server asked, or nothing shown.
    pub(super) fn complete_after(&mut self, cx: &mut Context<Self>) {
        if self.served.is_none() || !self.selected.is_empty() {
            return self.close_completion();
        }
        let at = self.cursor();
        let start = word_start(&self.text, at);
        if let Some(completing) = &mut self.completing {
            if completing.start == start && completing.narrow(&self.text[start..at]) {
                return;
            }
            self.completing = None;
        }
        let before = &self.text[..start];
        if at > start || before.ends_with('.') || before.ends_with("::") {
            self.ask_completion(start, cx);
        } else {
            self.close_completion();
        }
    }

    pub(super) fn close_completion(&mut self) {
        self.completing = None;
        self.completion_asked += 1;
        self.asking_completion = None;
    }

    fn ask_completion(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(path) = self.served.clone() else { return };
        self.completion_asked += 1;
        let asked = self.completion_asked;
        self.asking_completion = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(Some((text, line, character))) = this.update(cx, |editor, _| {
                (editor.completion_asked == asked).then(|| {
                    let (line, _, character) = crate::ui::code::place(&editor.text, editor.cursor());
                    (editor.text.clone(), line, character)
                })
            }) else {
                return;
            };
            let (send, answer) = futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = send.send(tau_services::lsp::complete(&path, &text, line, character));
            });
            let Ok(Ok(items)) = answer.await else { return };
            this.update(cx, |editor, cx| {
                let at = editor.cursor();
                if editor.completion_asked != asked || !editor.selected.is_empty() || word_start(&editor.text, at) != start {
                    return;
                }
                let mut completing = Completing::new(start, items);
                if completing.narrow(&editor.text[start..at]) {
                    editor.completing = Some(completing);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// What's picked, put in for the word typed so far.
    pub(super) fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(completing) = self.completing.take() else { return };
        let chosen = completing.chosen();
        let at = self.cursor();
        let from = chosen
            .from
            .map(|(line, character)| crate::ui::code::offset(&self.text, line, character))
            .filter(|from| *from <= at && !self.text[*from..at].contains('\n'))
            .unwrap_or(completing.start);
        let insert = chosen.insert.clone();
        self.close_completion();
        self.replace(from..at, &insert, false, cx);
    }

    /// The list, under the word, if one's shown.
    pub(super) fn completion_list(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let completing = self.completing.as_ref()?;
        let laid = self.laid.as_ref()?;
        let (at, height) = laid.position(completing.start)?;
        let place = laid.origin + at + point(px(-8.), height + px(2.));
        let theme = theme(cx);
        let rows = completing.shown.iter().enumerate().skip(completing.top).take(ROWS).map(|(n, &i)| {
            let item = &completing.items[i];
            let picked = n == completing.picked;
            div()
                .flex()
                .gap(px(12.))
                .px(px(8.))
                .py(px(1.))
                .rounded(px(4.))
                .when(picked, |row| row.bg(theme.selection))
                .child(div().flex_none().text_color(theme.foreground).when(picked, |label| label.font_weight(FontWeight::MEDIUM)).child(item.label.clone()))
                .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_color(theme.muted_foreground).child(item.detail.clone()))
        });
        let list = div()
            .id("completions")
            .min_w(px(220.))
            .max_w(px(560.))
            .p(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface)
            .shadow_md()
            .text_size(self.size() * 0.92)
            .line_height(self.line_height())
            .children(rows);
        Some(deferred(anchored().position(place).snap_to_window_with_margin(px(8.)).child(list)).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Completion {
        Completion { label: label.into(), insert: label.into(), from: None, detail: String::new(), filter: label.into() }
    }

    #[test]
    fn what_begins_with_the_typed_comes_before_what_merely_has_its_letters() {
        let items = [item("as_str"), item("Stream"), item("str_len"), item("push")];
        assert_eq!(fitting(&items, "str"), vec![1, 2, 0]);
        assert_eq!(fitting(&items, ""), vec![0, 1, 2, 3]);
    }

    #[test]
    fn the_word_starts_after_what_is_not_part_of_one() {
        assert_eq!(word_start("self.text", 9), 5);
        assert_eq!(word_start("a::", 3), 3);
        assert_eq!(word_start("héllo", 6), 0);
    }
}
