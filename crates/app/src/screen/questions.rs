//! Tau's strip: what's asked of the user, above the status bar, whichever session is shown.

use super::*;

impl Tau {
    /// Tau's strip, where the manager has it: what's asked of the user, if anything.
    pub(super) fn strip(&self, width: f32, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let asked = self.tree.questions();
        let root = self.tree.root();
        let slot = self.screens.get(&root)?.slot;
        let shown = self.tree.shown();
        let from = |at: Id| (Some(at) != shown).then(|| self.tree.get(at).map(|instance| instance.description())).flatten();
        let all = boxed().gap(16).children(asked.iter().map(|asked| question(asked, from(asked.at))));
        let drawn = draw(self, &all.into(), &mut Place::new(root, slot, false), width - 32., theme, window, cx);
        (!asked.is_empty()).then(|| div().flex_none().bg(theme.surface).border_t_1().border_color(theme.border).px(px(16.)).py(px(12.)).child(drawn))
    }
}

/// A question's choice, pressed: whose question, its tag (none: tau's own, whether to install a
/// plugin), and which choice.
pub(super) fn answered(pressed: &str) -> Option<(Id, Option<u64>, usize)> {
    let mut parts = pressed.strip_prefix(QUESTION)?.split(':');
    let at = parts.next()?.parse().ok()?;
    let tag = match parts.next()? {
        "-" => None,
        tag => Some(tag.parse().ok()?),
    };
    Some((at, tag, parts.next()?.parse().ok()?))
}

const QUESTION: &str = "tau-question:";

/// What's asked of the user, as tau's strip at the bottom of the window shows it: whose
/// question, if it's not the session shown's, and its choices.
fn question(asked: &tau_host::tree::Question, from: Option<String>) -> Node {
    let tag = asked.tag.map_or("-".to_string(), |tag| tag.to_string());
    let button = |n: usize, label: &str| {
        let color = if n == 0 { Color::Accent } else { Color::Muted };
        boxed().child(text(label)).press(format!("{QUESTION}{}:{tag}:{n}", asked.at)).pad(8, 3).round(3).color(color).hover(Color::User)
    };
    let buttons = boxed().row().gap(8).center().children(asked.choices.iter().enumerate().map(|(n, label)| button(n, label)));
    boxed()
        .gap(6)
        .children(from.map(|from| text(format!("From “{from}”")).color(Color::Dim).size(tau_protocol::size::SMALL)))
        .child(text(&asked.question).bold())
        .children(asked.detail.clone())
        .child(buttons)
        .into()
}
