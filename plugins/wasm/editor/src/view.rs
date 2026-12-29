//! How the editor looks: its tabs, the buffer shown, the find bar, and a Typst file typeset beside it.

use tau_protocol::{Color, Length, Mark, Node, Overflow, div, size, text};

use crate::buffer::Buffer;
use crate::complete::Completing;
use crate::{Editor, KEYS, find};

impl Editor {
    fn tabs(&self) -> Option<Node> {
        if self.buffers.len() < 2 {
            return None;
        }
        let tab = |ix: usize, buffer: &Buffer| {
            let shown = ix == self.current;
            let name = buffer.name().to_string();
            div()
                .row()
                .gap(8)
                .center()
                .pad(12, 5)
                .fill(if shown { Color::Background } else { Color::Surface })
                .press(format!("buffer:{}", buffer.key))
                .hover(Color::Background)
                .child(text(name).color(if shown { Color::Foreground } else { Color::Muted }))
                .child(div().child(text("×").color(Color::Dim)).press(format!("close:{}", buffer.key)).pad(4, 0).round(3).hover(Color::User))
        };
        Some(div().row().size(size::SMALL).fill(Color::Surface).children(self.buffers.iter().enumerate().map(|(ix, buffer)| tab(ix, buffer))).into())
    }

    pub(crate) fn layout(&self) -> Node {
        let Some(buffer) = self.buffers.get(self.current) else {
            return div().grow().center().child(text("Nothing open").color(Color::Dim)).into();
        };
        let editor = Node::Editor(tau_protocol::Editor {
            id: buffer.field(),
            size: Some(size::BODY),
            keys: KEYS.iter().chain(self.taking()).map(|keys| keys.to_string()).collect(),
            language: Some(buffer.path.clone()),
            code: true,
            ..tau_protocol::Editor::default()
        });
        let state = match &buffer.failed {
            Some(failed) => text(failed.clone()).color(Color::Danger),
            None => text(""),
        };
        let (line, column) = buffer.place();
        let bar = div()
            .row()
            .gap(12)
            .center()
            .pad(16, 4)
            .size(size::SMALL)
            .fill(Color::Surface)
            .child(text(buffer.path.clone()).color(Color::Muted))
            .child(state.grow())
            .child(text(format!("{line}:{column}")).color(Color::Dim));
        let typst = buffer.path.ends_with(".typ");
        let written = match self.previewing && typst {
            true => {
                let half = |s: &mut tau_protocol::Style| (s.min_width, s.min_height) = (Some(Length::Rem(0.)), Some(Length::Rem(0.)));
                let root = buffer.path.rsplit_once('/').map(|(folder, _)| if folder.is_empty() { "/".to_string() } else { folder.to_string() });
                let shown = Node::Preview { field: buffer.field(), root };
                let pane = div().id(format!("preview:{}", buffer.key)).grow().pad(24, 24).fill(Color::Surface).child(shown).style(|s| {
                    half(s);
                    s.overflow_y = Some(Overflow::Scroll);
                });
                div().row().grow().child(div().grow().child(editor).style(half)).child(pane).style(|s| s.min_height = Some(Length::Rem(0.)))
            }
            false => div().grow().child(editor).style(|s| s.min_height = Some(Length::Rem(0.))),
        };
        let writing = div().grow().children(self.tabs()).child(written).child(bar);
        match &self.seek {
            Some(seek) => writing.child(seek.view(&self.found())).into(),
            None => writing.into(),
        }
    }

    /// The marks of the buffer shown, as they are now: told it, if they changed.
    pub(crate) fn shown_marks(&self) -> Vec<Mark> {
        let Some(buffer) = self.buffers.get(self.current) else { return vec![] };
        let mut marks: Vec<Mark> = buffer.marks().collect();
        marks.extend(find::marks(&self.found(), self.seek.as_ref().and_then(|seek| seek.current)));
        marks.extend(self.ghost.mark());
        marks.extend(self.completing.as_ref().filter(|c| c.key == buffer.key).map(Completing::mark));
        marks
    }
}
