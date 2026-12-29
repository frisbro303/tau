//! The mouse: a click places the cursor (a double takes a word, a triple a line, dragging on
//! by as much), and what it rests on is asked about.

use super::*;

impl Editor {
    pub(super) fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(origin) = self.laid.as_ref().map(|laid| laid.origin) else { return };
        let at = self.index_at(event.position - origin);
        self.goal = None;
        if event.modifiers.platform && self.look.keys.iter().any(|keys| keys == CLICK) {
            self.select(at, at, cx);
            return cx.emit(EditorEvent::Key(CLICK.into()));
        }
        if event.modifiers.shift {
            self.dragging = Some((Grain::Char, at..at));
            return self.select_to(at, cx);
        }
        let grain = match event.click_count {
            1 => Grain::Char,
            2 => Grain::Word,
            _ => Grain::Line,
        };
        let picked = self.grain(grain, at);
        self.dragging = Some((grain, picked.clone()));
        (self.selected, self.reversed, self.typing) = (picked, false, false);
        self.told(cx);
    }

    /// What a click at `at` takes.
    fn grain(&self, grain: Grain, at: usize) -> Range<usize> {
        match grain {
            Grain::Char => at..at,
            Grain::Word => crate::ui::word_at(&self.text, at),
            Grain::Line => self.line_start(at)..self.next(self.line_end(at)),
        }
    }

    pub(super) fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging.is_none() {
            return self.hover(event.position, window, cx);
        }
        let (Some((grain, first)), Some(origin)) = (self.dragging.clone(), self.laid.as_ref().map(|laid| laid.origin)) else { return };
        let here = self.grain(grain, self.index_at(event.position - origin));
        self.reversed = here.start < first.start;
        self.selected = first.start.min(here.start)..first.end.max(here.end);
        self.reveal = true;
        self.told(cx);
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.dragging = None;
    }

    pub(super) fn hover_id(&self, cx: &Context<Self>) -> u64 {
        u64::MAX / 4 + cx.entity_id().as_u64()
    }

    /// What the word under the mouse is, as its owner says.
    fn hover(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.hover_id(cx);
        let found = (|| {
            self.look.code.then_some(())?;
            let laid = self.laid.as_ref()?;
            let at = laid.index_at(position - laid.origin);
            let word = crate::ui::word_at(&self.text, at);
            let ident = |c: char| c.is_alphanumeric() || c == '_';
            (!word.is_empty() && self.text[word.clone()].chars().all(ident)).then_some(())?;
            let (start, height) = laid.position(word.start)?;
            let (end, _) = laid.position(word.end)?;
            let right = if end.y == start.y { end.x } else { start.x + height };
            let hovered = Bounds::from_corners(laid.origin + start, laid.origin + point(right, start.y + height));
            hovered.contains(&position).then_some(())?;
            let on = tau_protocol::Peek::Field { id: self.look.id.clone(), at: word.start, word: self.text[word].to_string() };
            Some((crate::hover::Target::Asked(on), hovered))
        })();
        let this = cx.entity().downgrade();
        let ask: crate::hover::Ask = std::rc::Rc::new(move |msg, _, cx| {
            this.update(cx, |_, cx| cx.emit(EditorEvent::Asked(msg))).ok();
        });
        crate::hover::over(id, found, Some(ask), window, cx);
    }

    /// What its owner says of where the cursor is (what's wrong there, say), and how it's marked.
    pub(super) fn note_here(&self) -> Option<(&str, &tau_protocol::MarkStyle)> {
        let at = self.cursor();
        let notes = self.marks.iter().filter_map(|mark| match &mark.look {
            tau_protocol::Look::Note { text, style } if mark.from <= at && at <= mark.to => Some((mark.to - mark.from, text.as_str(), style)),
            _ => None,
        });
        notes.min_by_key(|(len, _, style)| (style.underline != Some(Color::Danger), *len)).map(|(_, text, style)| (text, style))
    }
}
