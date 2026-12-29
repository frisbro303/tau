//! What a word in code is, shown as the mouse rests on it. Code typeset with a link round
//! each line (`tau-code:<line>:<path>`, a file's, as the chat's edits and reads show it; or
//! `tau-word:<lang>`, code with no file) says where it's from; an editor's words are its own.
//! What's under the mouse is asked of the instance it's in (`Msg::Peek`), which says what it
//! is (`Cmd::Peek`): shown in a box under the word.

use std::time::Duration;

use gpui::{AnyElement, App, Bounds, Pixels, Window, anchored, deferred, div, point, prelude::*, px};
use tau_protocol::{Msg, Peek};

use crate::theme::Theme;

pub const ANCHOR: &str = "tau-code:";
/// After this in a `tau-press:` link, what's shown as the mouse rests on it: Typst.
pub const PEEK: char = '\u{1f}';
pub const WORD: &str = tau_typeset::WORD;
const REST: Duration = Duration::from_millis(350);
const WIDTH: f32 = 560.;
const TALLEST: f32 = 420.;
/// The block number the box's typeset text is picked as: far from any reply's.
const BLOCK: u64 = u64::MAX / 2;

/// What the mouse rests on: asked of its instance, or, a link that says what to show, that.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Asked(Peek),
    /// Not code: what a link says to show, as Typst.
    Shown(String),
}

/// What tells the instance a word's in what it's asked.
pub type Ask = std::rc::Rc<dyn Fn(Msg, &mut Window, &mut App)>;

#[derive(Default)]
struct State {
    /// What the mouse is on: the block it's in, the word, and where the word is in the window.
    on: Option<(u64, Target, Bounds<Pixels>)>,
    /// How many times something's been asked: what's said of an older ask isn't shown.
    asked: u64,
    /// What was asked last, and what's been said of it, as Typst, or nothing to say.
    said: Option<(u64, Target, Option<String>)>,
}

impl gpui::Global for State {}

impl State {
    /// The mouse is over block `id`, on `target` or on nothing: whether what it's on changed.
    fn over(&mut self, id: u64, target: Option<(Target, Bounds<Pixels>)>) -> bool {
        let was = self.on.as_ref().map(|(_, target, _)| target.clone());
        match target {
            None if self.on.as_ref().is_some_and(|(block, _, _)| *block == id) => self.on = None,
            None => return false,
            Some((target, word)) => self.on = Some((id, target, word)),
        }
        was != self.on.as_ref().map(|(_, target, _)| target.clone())
    }
}

/// Whether a link's round code: a line of a file, or code in a language.
pub fn anchor(url: &str) -> bool {
    url.starts_with(WORD) || url.strip_prefix(ANCHOR).and_then(|rest| rest.split_once(':')).is_some_and(|(line, _)| line.parse::<usize>().is_ok())
}

/// The mouse is over block `id`, on `target` (at `word`, in the window), or on nothing there:
/// once it rests, what it's on is asked with `ask`.
pub fn over(id: u64, target: Option<(Target, Bounds<Pixels>)>, ask: Option<Ask>, window: &mut Window, cx: &mut App) {
    if !cx.default_global::<State>().over(id, target) {
        return;
    }
    window.refresh();
    let Some(target) = cx.global::<State>().on.as_ref().map(|(_, target, _)| target.clone()) else { return };
    let state = cx.default_global::<State>();
    state.asked += 1;
    let asked = state.asked;
    if let Target::Shown(typst) = &target {
        state.said = Some((asked, target.clone(), Some(typst.clone())));
        return;
    }
    let (Some(ask), Target::Asked(on)) = (ask, target.clone()) else { return };
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(REST).await;
            cx.update(|window, cx| {
                if still_on(&target, cx) && cx.global::<State>().asked == asked {
                    cx.default_global::<State>().said = Some((asked, target, None));
                    ask(Msg::Peek { asked, on }, window, cx);
                }
            })
            .ok();
        })
        .detach();
}

/// What's said of `asked`: shown, if the mouse is still on it.
pub fn said(asked: u64, typst: Option<String>, cx: &mut App) {
    let state = cx.default_global::<State>();
    if let Some((was, _, said)) = &mut state.said
        && *was == asked
    {
        *said = typst;
        cx.refresh_windows();
    }
}

fn still_on(target: &Target, cx: &App) -> bool {
    cx.try_global::<State>().and_then(|s| s.on.as_ref()).is_some_and(|(_, on, _)| on == target)
}

/// What link `url` says to show as the mouse rests on it.
pub fn peek(url: &str) -> Option<&str> {
    url.split_once(PEEK).map(|(_, source)| source).filter(|source| !source.is_empty())
}

/// The mouse went elsewhere: what's shown goes.
pub fn clear(cx: &mut App) -> bool {
    cx.default_global::<State>().on.take().is_some()
}

/// The box, under the word the mouse rests on, if there's something to say of it.
pub fn popover(theme: &Theme, window: &Window, cx: &App) -> Option<AnyElement> {
    let (source, word) = {
        let s = cx.try_global::<State>()?;
        let (_, target, word) = s.on.as_ref()?;
        let (_, _, said) = s.said.as_ref().filter(|(_, about, _)| about == target)?;
        (said.clone()?, *word)
    };
    let width = WIDTH.min(f32::from(window.viewport_size().width) - 40.).max(200.);
    let shown = crate::typeset::whole("hover", &source, width, window, theme);
    let body = crate::nodes::render_shown(BLOCK, shown, theme.foreground, theme, None, None);
    let card = div()
        .occlude()
        .mt(px(4.))
        .max_w(px(width + 24.))
        .max_h(px(TALLEST))
        .overflow_hidden()
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .shadow_md()
        .child(body);
    let at = point(word.origin.x, word.origin.y + word.size.height);
    Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(2).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_link_says_its_line_and_file() {
        assert!(anchor("tau-code:12:/a/b:c.rs"));
        assert!(anchor("tau-word:rust"));
        assert!(!anchor("https://x") && !anchor("tau-code:x"));
    }
}
