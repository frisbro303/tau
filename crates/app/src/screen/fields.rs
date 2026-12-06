//! The fields an instance's plugin lays out: lines to type in.

use gpui::{Entity, Subscription};
use tau_protocol::When;

use super::*;
use crate::ui::text_field::{TextField, TextFieldEvent};

impl Tau {
    /// Its plugin's layout: the fields it has are made. What's typed goes to the one last asked
    /// for, or else that came last; one gone, to the one that had it before (`focus_order`).
    pub(super) fn lay_out(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.tree.get(at).and_then(|instance| instance.ui()).cloned() else { return };
        let mut wanted = vec![];
        fields_in(&node, &mut wanted);
        let mut had = vec![];
        if let Some(laid) = &self.screen(at, cx).laid {
            fields_in(laid, &mut had);
        }
        self.screen(at, cx).laid = Some(node);
        for (id, placeholder) in &wanted {
            if !self.screen(at, cx).fields.contains_key(id) {
                let field = self.field(at, id.clone(), window, cx);
                self.screen(at, cx).fields.insert(id.clone(), field);
            }
            let line = self.screen(at, cx).fields[id].line.clone();
            line.update(cx, |line, cx| line.set_placeholder(placeholder.clone(), cx));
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
        if !self.tree.is_shown(at) || now == before {
            return;
        }
        let root = at == self.tree.root();
        match now {
            Some(id) => {
                let line = self.screens[&at].fields[&id].line.clone();
                if root && new.contains(&&id) {
                    line.update(cx, |line, cx| line.set_text(String::new(), cx));
                }
                line.read(cx).focus(window);
            }
            None => {
                if root && let Some(shown) = self.tree.shown() {
                    self.show(shown, window, cx);
                }
                self.take_keys(at, window);
            }
        }
    }

    /// The field that takes what's typed: moved to the end of the order, and focused if it's shown.
    pub(super) fn focus_field(&mut self, at: Id, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.tree.is_shown(at);
        let screen = self.screen(at, cx);
        if !screen.fields.contains_key(id) {
            return;
        }
        screen.focus_order.retain(|had| had != id);
        screen.focus_order.push(id.to_string());
        if shown {
            screen.fields[id].line.read(cx).focus(window);
        }
    }

    /// A field, `id`: what's typed in it, and its keys, told.
    fn field(&mut self, at: Id, id: String, window: &mut Window, cx: &mut Context<Self>) -> Field {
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
        Field { line: view, _subscription: subscription }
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
        let line = self.screens[&at].fields[&id].line.clone();
        line.update(cx, |field, cx| field.type_in(typed.encode_utf8(&mut [0; 4]), cx));
        cx.notify();
        true
    }

    /// The first field it lays out: where what's dropped on it goes.
    pub(super) fn first_field(&self, at: Id) -> Option<&Entity<TextField>> {
        let screen = self.screens.get(&at)?;
        let mut all = vec![];
        fields_in(screen.laid.as_ref()?, &mut all);
        all.iter().find_map(|(id, _)| screen.fields.get(id).map(|field| &field.line))
    }

    /// The field that takes what's typed.
    pub(super) fn focused_field(&self, at: Id) -> Option<&Field> {
        let screen = self.screens.get(&at)?;
        screen.focus_order.last().and_then(|id| screen.fields.get(id))
    }
}

pub(super) struct Field {
    pub(super) line: Entity<TextField>,
    pub(super) _subscription: Subscription,
}

/// The fields in `node`, in order: their ids and placeholders.
pub(super) fn fields_in(node: &Node, out: &mut Vec<(String, String)>) {
    match node {
        Node::Field { id, placeholder } => out.push((id.clone(), placeholder.clone())),
        Node::Div(div) => div.children.iter().for_each(|child| fields_in(child, out)),
        _ => {}
    }
}
