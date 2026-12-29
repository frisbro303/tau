//! What could be put in at a place, as its plugin marks it (`Look::Choices`): a list under the
//! place, the one picked marked. Moving through it and taking one are the plugin's (its keys).

use gpui::prelude::FluentBuilder;
use gpui::{AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, anchored, deferred, div, point, px};
use tau_protocol::Look;

use super::Editor;
use crate::theme::theme;

/// Rows shown at once.
const ROWS: usize = 10;

/// The first row shown, so that `picked` is.
fn top(picked: usize) -> usize {
    picked.saturating_sub(ROWS - 1)
}

impl Editor {
    /// The list, under its place, if one's marked.
    pub(super) fn choices(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (from, choices, picked) = self.marks.iter().find_map(|mark| match &mark.look {
            Look::Choices { choices, picked } if !choices.is_empty() => Some((mark.from, choices, *picked)),
            _ => None,
        })?;
        let laid = self.laid.as_ref()?;
        let (at, height) = laid.position(from.min(self.text.len()))?;
        let place = laid.origin + at + point(px(-8.), height + px(2.));
        let theme = theme(cx);
        let rows = choices.iter().enumerate().skip(top(picked)).take(ROWS).map(|(n, choice)| {
            let picked = n == picked;
            div()
                .flex()
                .gap(px(12.))
                .px(px(8.))
                .py(px(1.))
                .rounded(px(4.))
                .when(picked, |row| row.bg(theme.selection))
                .child(div().flex_none().text_color(theme.foreground).when(picked, |label| label.font_weight(FontWeight::MEDIUM)).child(choice.label.clone()))
                .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_color(theme.muted_foreground).child(choice.detail.clone()))
        });
        let list = div()
            .id("choices")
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

    #[test]
    fn the_picked_row_is_always_shown() {
        assert_eq!(top(0), 0);
        assert_eq!(top(9), 0);
        assert_eq!(top(10), 1);
    }
}
