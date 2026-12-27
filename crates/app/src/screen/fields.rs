//! The fields an instance's plugin lays out: lines to type in, and editors.

use gpui::{Entity, Subscription};
use tau_protocol::When;

use super::*;
use crate::ui::editor::{Editor, EditorEvent};
use crate::ui::text_field::{TextField, TextFieldEvent};

impl Tau {
    /// Its plugin's layout: the fields it has are made. What's typed goes to the one last asked
    /// for, or else that came last; one gone, to the one that had it before (`focus_order`).
    pub(super) fn lay_out(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.tree.get(at) else { return };
        let Some(ui) = instance.ui().cloned() else { return };
        let mut inside = vec![];
        for block in instance.blocks() {
            fields_in(&block.node, &mut inside);
        }
        let node = match inside.is_empty() {
            true => ui,
            false => tau_protocol::div()
                .child(ui)
                .children(instance.blocks().iter().map(|block| block.node.clone()).filter(|node| {
                    let mut found = vec![];
                    fields_in(node, &mut found);
                    !found.is_empty()
                }))
                .into(),
        };
        let mut wanted = vec![];
        fields_in(&node, &mut wanted);
        let mut had = vec![];
        let first = self.screen(at, cx).laid.is_none();
        if let Some(laid) = &self.screen(at, cx).laid {
            fields_in(laid, &mut had);
        }
        self.screen(at, cx).laid = Some(node);
        for (id, want) in &wanted {
            let fits = matches!(
                (self.screen(at, cx).fields.get(id).map(|field| &field.view), want),
                (Some(View::Line(_)), Wanted::Line(_)) | (Some(View::Text(_)), Wanted::Text(_))
            );
            if !fits {
                let field = self.field(at, id.clone(), want, window, cx);
                self.screen(at, cx).fields.insert(id.clone(), field);
            }
            match (&self.screen(at, cx).fields[id].view, want) {
                (View::Line(line), Wanted::Line(placeholder)) => line.clone().update(cx, |line, cx| line.set_placeholder(placeholder.clone(), cx)),
                (View::Text(editor), Wanted::Text(look)) => editor.clone().update(cx, |editor, cx| editor.set_look(look.clone(), cx)),
                _ => {}
            }
        }
        let screen = self.screen(at, cx);
        let before = screen.focus_order.last().cloned();
        screen.focus_order.retain(|id| wanted.iter().any(|(want, _)| want == id));
        let new: Vec<&String> = wanted.iter().map(|(id, _)| id).filter(|id| !had.iter().any(|(was, _)| was == *id)).collect();
        for id in new.iter().rev() {
            screen.focus_order.retain(|had| had != *id);
            screen.focus_order.push(id.to_string());
        }
        let now = screen.focus_order.last().cloned();
        if !self.tree.is_shown(at) || (now == before && !first) {
            return;
        }
        let root = at == self.tree.root();
        match now {
            Some(id) => {
                let view = &self.screens[&at].fields[&id].view;
                if root && new.contains(&&id) {
                    view.set_text(String::new(), cx);
                }
                view.focus(window, cx);
            }
            None => {
                if root && let Some(shown) = self.tree.shown() {
                    self.show(shown, window, cx);
                }
                self.take_keys(at, window, cx);
            }
        }
    }

    /// The field that takes what's typed: moved to the end of the order, and focused if it's shown.
    pub(super) fn focus_field(&mut self, at: Id, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.tree.is_shown(at);
        let screen = self.screen(at, cx);
        screen.showing = Some((id.to_string(), super::blocks::SHOWING_FRAMES));
        if !screen.fields.contains_key(id) {
            let handle = screen.boxes.borrow_mut().entry(id.to_string()).or_insert_with(|| cx.focus_handle()).clone();
            screen.keys_to = Some(id.to_string());
            if shown {
                window.focus(&handle, cx);
            }
            return;
        }
        screen.focus_order.retain(|had| had != id);
        screen.focus_order.push(id.to_string());
        if shown {
            screen.fields[id].view.focus(window, cx);
        }
    }

    /// A field, `id`: what's typed in it, and its keys, told.
    fn field(&mut self, at: Id, id: String, want: &Wanted, window: &mut Window, cx: &mut Context<Self>) -> Field {
        if let Wanted::Text(look) = want {
            let view = cx.new(|cx| Editor::new(look.clone(), cx));
            let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                let field = id.clone();
                let event = match event.clone() {
                    EditorEvent::Open { path, line, character } => {
                        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
                        let props = serde_json::json!({ "path": path, "at": { "line": line, "character": character, "n": n }, "show": true });
                        let root = this.tree.root();
                        return this.tell(root, Msg::Start { plugin: "editor".into(), props }, window, cx);
                    }
                    EditorEvent::Edited { from, to, text } => Msg::Edited { field, from, to, text },
                    EditorEvent::Selected(range) => Msg::Selected { field, from: range.start, to: range.end },
                    EditorEvent::Key(keys) => Msg::Key { field: Some(field), key: Key::Shortcut(keys) },
                };
                this.tell(at, event, window, cx);
            });
            return Field { view: View::Text(view), _subscription: subscription };
        }
        let view = cx.new(|cx| TextField::new("", "", cx));
        let subscription = cx.subscribe_in(&view, window, move |this, view, event, window, cx| {
            let field = id.clone();
            let key = |key| Msg::Key { field: Some(field.clone()), key };
            let entered = |when| Msg::Entered { field: field.clone(), text: view.read(cx).expanded(), when };
            let event = match event {
                TextFieldEvent::Changed => Msg::Typed { field: field.clone(), text: view.read(cx).text().to_string() },
                TextFieldEvent::Submit => entered(When::Next),
                TextFieldEvent::SubmitNow => entered(When::Now),
                TextFieldEvent::SubmitLater => entered(When::Later),
                TextFieldEvent::Cancel => key(Key::Escape),
                TextFieldEvent::Up => key(Key::Up),
                TextFieldEvent::Down => key(Key::Down),
                TextFieldEvent::FastUp => key(Key::FastUp),
                TextFieldEvent::FastDown => key(Key::FastDown),
                TextFieldEvent::Complete => key(Key::Tab),
                TextFieldEvent::CompleteBack => key(Key::BackTab),
            };
            this.tell(at, event, window, cx);
        });
        Field { view: View::Line(view), _subscription: subscription }
    }

    /// What's typed with no field focused, in the one that takes what's typed, or its first:
    /// whether there was one.
    pub(super) fn type_in(&mut self, at: Id, typed: char, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let screen = self.screens.get(&at);
        let mut all = vec![];
        if let Some(laid) = screen.and_then(|screen| screen.laid.as_ref()) {
            fields_in(laid, &mut all);
        }
        let last = screen.and_then(|screen| screen.focus_order.last().filter(|id| screen.fields.contains_key(*id)).cloned());
        let Some(id) = last.or_else(|| all.into_iter().map(|(id, _)| id).find(|id| screen.is_some_and(|screen| screen.fields.contains_key(id)))) else {
            return false;
        };
        self.focus_field(at, &id, window, cx);
        self.screens[&at].fields[&id].view.type_in(typed.encode_utf8(&mut [0; 4]), cx);
        cx.notify();
        true
    }

    /// The first field it lays out: where what's dropped on it goes.
    pub(super) fn first_field(&self, at: Id) -> Option<&Entity<TextField>> {
        let screen = self.screens.get(&at)?;
        let mut all = vec![];
        fields_in(screen.laid.as_ref()?, &mut all);
        all.iter().find_map(|(id, _)| screen.fields.get(id).and_then(|field| field.view.line()))
    }

    /// The field that takes what's typed.
    pub(super) fn focused_field(&self, at: Id) -> Option<&Field> {
        let screen = self.screens.get(&at)?;
        screen.focus_order.last().and_then(|id| screen.fields.get(id))
    }
}

pub(super) struct Field {
    pub(super) view: View,
    pub(super) _subscription: Subscription,
}

/// A line to type in, or an editor.
pub(super) enum View {
    Line(Entity<TextField>),
    Text(Entity<Editor>),
}

/// What a layout wants of a field: a line, with its placeholder, or an editor, looking as it says.
#[derive(Clone, PartialEq)]
pub(super) enum Wanted {
    Line(String),
    Text(tau_protocol::Editor),
}

impl View {
    pub(super) fn line(&self) -> Option<&Entity<TextField>> {
        match self {
            View::Line(line) => Some(line),
            View::Text(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn text<'a>(&self, cx: &'a App) -> &'a str {
        match self {
            View::Line(line) => line.read(cx).text(),
            View::Text(editor) => editor.read(cx).text(),
        }
    }

    pub(super) fn set_text(&self, text: String, cx: &mut App) {
        match self {
            View::Line(line) => line.update(cx, |line, cx| line.set_text(text, cx)),
            View::Text(editor) => editor.update(cx, |editor, cx| editor.set_text(text, cx)),
        }
    }

    pub(super) fn type_in(&self, text: &str, cx: &mut App) {
        match self {
            View::Line(line) => line.update(cx, |line, cx| line.type_in(text, cx)),
            View::Text(editor) => editor.update(cx, |editor, cx| editor.typed(text, cx)),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = match self {
            View::Line(line) => line.read(cx).focus_handle(cx),
            View::Text(editor) => editor.read(cx).focus_handle(cx),
        };
        window.focus(&handle, cx);
    }

    #[cfg(test)]
    pub(super) fn focused(&self, window: &Window, cx: &App) -> bool {
        match self {
            View::Line(line) => gpui::Focusable::focus_handle(line.read(cx), cx).is_focused(window),
            View::Text(editor) => gpui::Focusable::focus_handle(editor.read(cx), cx).is_focused(window),
        }
    }

    pub(super) fn element(&self) -> AnyElement {
        match self {
            View::Line(line) => div().w_full().child(line.clone()).into_any_element(),
            View::Text(editor) => div().flex_1().min_h_0().w_full().child(editor.clone()).into_any_element(),
        }
    }
}

/// The fields in `node`, in order: their ids and what they're to be.
pub(super) fn fields_in(node: &Node, out: &mut Vec<(String, Wanted)>) {
    match node {
        Node::Field { id, placeholder } => out.push((id.clone(), Wanted::Line(placeholder.clone()))),
        Node::Editor(look) => out.push((look.id.clone(), Wanted::Text(look.clone()))),
        Node::Div(div) => div.children.iter().for_each(|child| fields_in(child, out)),
        _ => {}
    }
}
