//! What helps as code is written: what's likely typed next, shown grey (`ghost.complete`); what
//! could be typed, offered under the word (`lsp.complete`); where something's made (`lsp.definition`,
//! ⌘-click); and what a word is (`lsp.hover`), as the mouse rests on it.

use tau_protocol::calls::{ghost as ghostly, lsp};
use tau_protocol::{Cmd, Error};
use tau_sdk::tasks::{self, call, sleep, then};

use crate::complete::{self, Completing};
use crate::{Editor, buffer, ghost};

impl Editor {
    /// What's likely typed next in buffer `key`, asked for once typing pauses.
    pub(crate) fn ask_ghost(&mut self, key: u64) {
        self.ghost.asking = Some(tasks::spawn(sleep(ghost::PAUSE), move |editor: &mut Editor, ()| {
            editor.ghost_now(key);
            vec![]
        }));
    }

    /// Typing paused in buffer `key`: what's likely typed next asked for, if it's still the one
    /// shown, nothing's selected, and there's room for more on the line.
    fn ghost_now(&mut self, key: u64) {
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key) else { return };
        let (at, to) = buffer.selected;
        if self.ghost.off || at != to || !ghost::room_after(&buffer.text, at) {
            return;
        }
        let asked = ghostly::Complete { path: buffer.path.clone(), text: buffer.text.clone(), at };
        let said = then(move |editor: &mut Editor, said, _: &mut Vec<Cmd>| editor.ghost_said(key, at, said));
        self.ghost.asking = Some(tasks::spawn(call(asked), said));
    }

    fn ghost_said(&mut self, key: u64, at: usize, said: Result<String, Error>) {
        self.ghost.asking = None;
        let still = self.buffers.get(self.current).is_some_and(|buffer| buffer.key == key && buffer.selected == (at, at));
        match said {
            Ok(text) if still && !text.trim().is_empty() => self.ghost.shown = Some((at, text)),
            Err(why) if why.lasting() => self.ghost.off = true,
            _ => {}
        }
    }

    /// After `from..to` of buffer `key` became `text`: what could be typed narrowed, or asked
    /// for once typing pauses, or let go.
    pub(crate) fn complete_after(&mut self, key: u64, from: usize, to: usize, text: &str) {
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key && buffer.served == Some(true)) else {
            return self.close_completion();
        };
        let mut chars = text.chars();
        let one = (from == to && chars.next().is_some() && chars.next().is_none())
            || (text.is_empty() && to > from && buffer.text[..from].chars().count() + 1 == buffer.text[..to.min(buffer.text.len())].chars().count());
        let at = if text.is_empty() { from } else { from + text.len() };
        if !one || at > buffer.text.len() {
            return self.close_completion();
        }
        let start = complete::word_start(&buffer.text, at);
        if let Some(completing) = &mut self.completing
            && completing.key == key
            && completing.start == start
            && completing.narrow(&buffer.text[start..at])
        {
            return;
        }
        self.completing = None;
        if !complete::worth_asking(&buffer.text, at) {
            return self.close_completion();
        }
        let asked = lsp::Complete { path: buffer.path.clone(), text: buffer.text.clone(), at };
        let work = async move {
            sleep(complete::PAUSE).await;
            call(asked).await
        };
        self.asking = Some(tasks::spawn(
            work,
            then(move |editor: &mut Editor, said: Result<Vec<complete::Item>, Error>, _: &mut Vec<Cmd>| editor.choices(key, start, said)),
        ));
    }

    /// What could be typed at the word starting at `start` in buffer `key`, said: shown, narrowed
    /// to what's typed of it, if the cursor's still in it.
    pub(crate) fn choices(&mut self, key: u64, start: usize, said: Result<Vec<complete::Item>, Error>) {
        self.asking = None;
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key) else { return };
        let (here, to) = buffer.selected;
        if here != to || here < start || complete::word_start(&buffer.text, here) != start {
            return;
        }
        let mut completing = Completing::new(key, start, said.unwrap_or_default());
        if completing.narrow(&buffer.text[start..here]) {
            self.completing = Some(completing);
        }
    }

    pub(crate) fn close_completion(&mut self) {
        self.completing = None;
        self.asking = None;
    }

    /// What's picked, put in for the word typed so far.
    pub(crate) fn take_completion(&mut self, out: &mut Vec<Cmd>) {
        let Some(completing) = self.completing.take() else { return };
        self.asking = None;
        let Some(chosen) = completing.chosen().cloned() else { return };
        let Some(buffer) = self.buffers.get_mut(self.current).filter(|buffer| buffer.key == completing.key) else { return };
        let at = buffer.selected.1.min(buffer.text.len());
        let from =
            chosen.from.filter(|from| *from <= at && buffer.text.is_char_boundary(*from) && !buffer.text[*from..at].contains('\n')).unwrap_or(completing.start);
        out.push(Cmd::Edit { id: buffer.field(), from, to: at, text: chosen.insert.clone() });
        buffer.typed(from, at, &chosen.insert);
        let after = from + chosen.insert.len();
        buffer.selected = (after, after);
        out.push(Cmd::Select { id: buffer.field(), from: after, to: after });
    }

    /// Where what's at the cursor is made: gone to, in its buffer.
    pub(crate) fn find_definition(&mut self) {
        let buffer = self.buffer();
        if buffer.served != Some(true) {
            return;
        }
        let asked = lsp::Definition { path: buffer.path.clone(), text: buffer.text.clone(), at: buffer.selected.1 };
        let found = |editor: &mut Editor, said: Result<Option<lsp::Place>, Error>, out: &mut Vec<Cmd>| {
            if let Ok(Some(place)) = said {
                editor.open(place.path, Some((place.line, place.character)), out);
            }
        };
        self.finding = Some(tasks::spawn(call(asked), then(found)));
    }

    /// What the word at `at` in editor `field` is, as its server says.
    pub(crate) fn peek(&mut self, asked: u64, field: &str, at: usize, word: String) {
        let Some(buffer) = self.buffers.iter().find(|buffer| buffer.field() == field && buffer.served == Some(true)) else { return };
        let (line, column) = buffer::place(&buffer.text, at);
        let hover = lsp::Hover { path: buffer.path.clone(), line: line + 1, column, word };
        let said =
            move |_: &mut Editor, said: Result<Option<lsp::Hovered>, Error>| vec![Cmd::Peek { asked, typst: said.ok().flatten().map(|said| said.typst) }];
        tasks::spawn(call(hover), said).detach();
    }

    /// What's shown grey, taken: typed in, the cursor after it.
    pub(crate) fn take_ghost(&mut self, out: &mut Vec<Cmd>) {
        let Some((at, text)) = self.ghost.shown.clone() else { return };
        self.ghost.let_go();
        let buffer = self.buffer_mut();
        if buffer.selected != (at, at) || at > buffer.text.len() {
            return;
        }
        out.push(Cmd::Edit { id: buffer.field(), from: at, to: at, text: text.clone() });
        buffer.typed(at, at, &text);
        let after = at + text.len();
        buffer.selected = (after, after);
        out.push(Cmd::Select { id: buffer.field(), from: after, to: after });
    }

    /// The keys taken for what's shown at the cursor: what could be typed, or what's likely next.
    pub(crate) fn taking(&self) -> &'static [&'static str] {
        match (&self.completing, &self.ghost.shown) {
            (Some(_), _) => &complete::KEYS,
            (None, Some(_)) => &[ghost::TAKE, ghost::LET_GO],
            (None, None) => &[],
        }
    }
}
