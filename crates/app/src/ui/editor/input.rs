use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, px, size};

use super::Editor;

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = crate::ui::from_utf16(&self.text, range.start)..crate::ui::from_utf16(&self.text, range.end);
        actual.replace(crate::ui::to_utf16(&self.text, range.start)..crate::ui::to_utf16(&self.text, range.end));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = crate::ui::to_utf16(&self.text, self.selected.start)..crate::ui::to_utf16(&self.text, self.selected.end);
        Some(UTF16Selection { range, reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| crate::ui::to_utf16(&self.text, range.start)..crate::ui::to_utf16(&self.text, range.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|r| crate::ui::from_utf16(&self.text, r.start)..crate::ui::from_utf16(&self.text, r.end));
        match range.or(self.marked.clone()) {
            Some(range) => self.replace(range, text, false, cx),
            None => {
                let ghost = self.ghost.take();
                self.type_in(text, cx);
                let mut chars = text.chars();
                if let (Some(_), None, true) = (chars.next(), chars.next(), self.look.code) {
                    self.complete_after(cx);
                    self.ghost_after(ghost, text, cx);
                } else {
                    self.close_completion();
                    self.drop_ghost();
                }
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| crate::ui::from_utf16(&self.text, r.start)..crate::ui::from_utf16(&self.text, r.end))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.replace(range.clone(), text, false, cx);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(r) = new_selected {
            self.selected = range.start + crate::ui::from_utf16(text, r.start)..range.start + crate::ui::from_utf16(text, r.end);
        }
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let start = crate::ui::from_utf16(&self.text, range.start);
        let laid = self.laid.as_ref()?;
        let (at, height) = laid.position(start)?;
        Some(Bounds::new(laid.origin + at, size(px(2.), height)))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let origin = self.laid.as_ref()?.origin;
        Some(crate::ui::to_utf16(&self.text, self.index_at(at - origin)))
    }
}
