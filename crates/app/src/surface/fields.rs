//! The fields its plugin lays out: lines to type in, and editors.

use super::*;

impl Surface {
    /// Its plugin's layout: the fields it has are made. What's typed goes to the one last asked
    /// for, or else that came last; one gone, to the one that had it before (`focus_order`).
    pub(super) fn lay_out(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted = vec![];
        fields_in(&node, &mut wanted);
        let had: Vec<(String, Wanted)> = self
            .layout
            .as_ref()
            .map(|layout| {
                let mut had = vec![];
                fields_in(layout, &mut had);
                had
            })
            .unwrap_or_default();
        self.layout = Some(node);
        for (id, want) in &wanted {
            let fits =
                matches!((self.fields.get(id).map(|field| &field.view), want), (Some(View::Line(_)), Wanted::Line(_)) | (Some(View::Text(_)), Wanted::Text(_)));
            if !fits {
                let field = self.field(id.clone(), want, window, cx);
                self.fields.insert(id.clone(), field);
            }
            match (&self.fields[id].view, want) {
                (View::Line(line), Wanted::Line(placeholder)) => line.update(cx, |line, cx| line.set_placeholder(placeholder.clone(), cx)),
                (View::Text(editor), Wanted::Text(look)) => editor.update(cx, |editor, cx| editor.set_look(look.clone(), cx)),
                _ => {}
            }
        }
        let before = self.focus_order.last().cloned();
        self.focus_order.retain(|id| wanted.iter().any(|(want, _)| want == id));
        let new: Vec<&String> = wanted.iter().map(|(id, _)| id).filter(|id| !had.iter().any(|(was, _)| was == *id)).collect();
        for id in new.iter().rev() {
            self.focus_order.retain(|had| had != *id);
            self.focus_order.push(id.to_string());
        }
        let now = self.focus_order.last().cloned();
        if !self.shown || now == before {
            return;
        }
        match now {
            Some(id) => {
                if self.root && new.contains(&&id) {
                    self.fields[&id].view.set_text(String::new(), cx);
                }
                self.fields[&id].view.focus(window, cx);
            }
            None => {
                if self.root
                    && let Some(key) = self.focused
                {
                    self.focus(key, window, cx);
                }
                self.take_keys(window);
            }
        }
    }

    /// The field that takes what's typed: moved to the end of the order, and focused if it's shown.
    pub(super) fn focus_field(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get(id) else { return };
        self.focus_order.retain(|had| had != id);
        self.focus_order.push(id.to_string());
        if self.shown {
            field.view.focus(window, cx);
        }
    }

    /// A field, `id`: what's typed in it, and its keys, told.
    pub(super) fn field(&mut self, id: String, want: &Wanted, window: &mut Window, cx: &mut Context<Self>) -> Field {
        if let Wanted::Text(look) = want {
            let view = cx.new(|cx| Editor::new(look.clone(), cx));
            let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                let field = id.clone();
                let event = match event.clone() {
                    EditorEvent::Edited { from, to, text } => Event::Edited { field, from, to, text },
                    EditorEvent::Selected(range) => Event::Selected { field, from: range.start, to: range.end },
                    EditorEvent::Keystroke(keystroke) => Event::Keystroke { field, keystroke },
                };
                this.tell(event, window, cx);
            });
            return Field { view: View::Text(view), _subscription: subscription };
        }
        let view = cx.new(|cx| TextField::new("", "", cx));
        let subscription = cx.subscribe_in(&view, window, move |this, view, event, window, cx| {
            let field = id.clone();
            let key = |key| Event::Key { field: Some(field.clone()), key };
            let entered = |when| Event::Entered { field: field.clone(), text: view.read(cx).expanded(), when };
            let event = match event {
                TextFieldEvent::Changed => Event::Typed { field: field.clone(), text: view.read(cx).text().to_string() },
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
            this.tell(event, window, cx);
        });
        Field { view: View::Line(view), _subscription: subscription }
    }

    /// The first field it lays out: where what's dropped on it goes.
    pub(super) fn first_field(&self) -> Option<&Entity<TextField>> {
        let mut all = vec![];
        fields_in(self.layout.as_ref()?, &mut all);
        all.iter().find_map(|(id, _)| match self.fields.get(id).map(|field| &field.view) {
            Some(View::Line(line)) => Some(line),
            _ => None,
        })
    }

    /// The field that takes what's typed.
    pub(super) fn focused_field(&self) -> Option<&Field> {
        self.focus_order.last().and_then(|id| self.fields.get(id))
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

    pub(super) fn focus(&self, window: &mut Window, cx: &App) {
        match self {
            View::Line(line) => line.read(cx).focus(window),
            View::Text(editor) => editor.read(cx).focus(window),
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
        Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().for_each(|child| fields_in(child, out)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| fields_in(child, out)),
        Node::Over { under, over } => {
            fields_in(under, out);
            fields_in(over, out);
        }
        _ => {}
    }
}
