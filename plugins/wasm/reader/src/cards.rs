//! Flashcards made of what's read: asked of a model, proposed beside their passage, and added
//! to the deck (`cards.add`) as they're taken.

use tau_protocol::{AgentId, Cmd, calls};
use tau_sdk::tasks::{self, files, then};

use crate::{KEYS, MADE, MADE_FOR, Making, Note, Proposed, Reader, Said, deck, thread};

impl Reader {
    fn card_added(&mut self, said: Result<(), tau_protocol::Error>, out: &mut Vec<Cmd>) {
        if let Some(Note { page, glyphs, said: Said::Adding { left, added } }) = self.made.take() {
            if said.is_ok() && !self.carded.contains(&(page, glyphs)) {
                self.carded.push((page, glyphs));
                out.push(Cmd::Save);
            }
            if said.is_ok() {
                self.read_deck();
            }
            let said = match said {
                Err(why) => Said::Failed(format!("Couldn't add it: {why}")),
                Ok(_) if left > 1 => Said::Adding { left: left - 1, added: added + 1 },
                Ok(_) => Said::Added(added + 1),
            };
            self.note(page, glyphs, said, out);
        }
    }

    /// The deck read: what's in it known, so what's made isn't made again.
    pub(crate) fn read_deck(&mut self) {
        let read = |reader: &mut Reader, text: Result<String, tau_protocol::Error>, _: &mut Vec<Cmd>| {
            reader.deck = text.map(|text| deck::cards(&text)).unwrap_or_default()
        };
        self.reading_deck = Some(tasks::spawn(files::read(deck::FILE), then(read)));
    }

    pub(crate) fn flashcard(&mut self, out: &mut Vec<Cmd>) {
        out.push(Cmd::FocusField(KEYS.into()));
        let Some((page, from, to)) = self.selection.take() else { return };
        let agent = self.new_agent();
        let name = self.path.as_deref().unwrap_or("the PDF");
        let words = self.pages[page].words(from..to);
        let prompt = format!("{}\n\n{}", thread::whole(&self.pages, name), thread::carded(page + 1, &words));
        self.making.push(Making { agent, page, glyphs: (from, to), reply: String::new() });
        self.working.push(agent);
        self.tick(out);
        out.push(tau_sdk::send(calls::agent::Run { agent, prompt }));
        out.push(Cmd::Save);
    }

    pub(crate) fn made(&mut self, making: Making, out: &mut Vec<Cmd>) {
        let cards = thread::cards(&making.reply);
        self.read_deck();
        match cards.is_empty() {
            false => self.proposed.push(Proposed { page: making.page, glyphs: making.glyphs, cards }),
            true => self.note(making.page, making.glyphs, Said::Failed("The model didn't write a card".into()), out),
        }
    }

    pub(crate) fn note(&mut self, page: usize, glyphs: (usize, usize), said: Said, out: &mut Vec<Cmd>) {
        if !matches!(said, Said::Adding { .. }) {
            out.push(Cmd::Wake { after: MADE_FOR, tag: MADE.into() });
        }
        self.made = Some(Note { page, glyphs, said });
    }

    pub(crate) fn accept(&mut self, k: usize, one: Option<usize>, add: bool, out: &mut Vec<Cmd>) {
        out.push(Cmd::FocusField(KEYS.into()));
        let Some(proposed) = self.proposed.get_mut(k) else { return };
        let taken: Vec<(String, String)> = match one {
            Some(i) if i < proposed.cards.len() => vec![proposed.cards.remove(i)],
            Some(_) => return,
            None => std::mem::take(&mut proposed.cards),
        };
        let (page, glyphs) = (proposed.page, proposed.glyphs);
        if proposed.cards.is_empty() {
            self.proposed.remove(k);
        }
        let all = taken.len();
        let taken: Vec<(String, String)> = taken.into_iter().filter(|(front, _)| !self.known(front)).collect();
        if add && all > 0 && taken.is_empty() {
            return self.note(page, glyphs, Said::Failed(if all > 1 { "They're in the deck already" } else { "It's in the deck already" }.into()), out);
        }
        if !add || taken.is_empty() {
            return;
        }
        let path = self.path.clone().unwrap_or_default();
        let on = &self.pages[page];
        let range = glyphs.0..glyphs.1;
        let marks: Vec<(f32, f32, f32, f32)> = on.boxes(range.clone()).iter().map(|b| (b.x, b.y, b.width, b.height)).collect();
        let peek = thread::peek(&path, page + 1, on.width, on.height, &marks);
        let source = calls::cards::Source { path, page: page + 1, quote: on.words(range), glyphs: Some(glyphs), peek: Some(peek) };
        let (left, added) = match &self.made {
            Some(Note { said: Said::Adding { left, added }, .. }) => (*left, *added),
            _ => (0, 0),
        };
        for (front, back) in &taken {
            let added = then(|reader: &mut Reader, said: Result<calls::Told, tau_protocol::Error>, out: &mut Vec<Cmd>| reader.card_added(said.map(drop), out));
            let add = calls::cards::Add { front: front.clone(), back: back.clone(), source: Some(source.clone()) };
            tasks::spawn(tasks::call(add), added).detach();
        }
        self.note(page, glyphs, Said::Adding { left: left + taken.len(), added }, out);
    }

    pub(crate) fn known(&self, front: &str) -> bool {
        self.deck.iter().any(|made| deck::alike(&made.front, front))
    }

    /// The flashcards a thread's answer wrote, proposed at its passage, the thread put away
    /// so they're seen.
    pub(crate) fn thread_carded(&mut self, agent: AgentId, out: &mut Vec<Cmd>) {
        let Some(k) = self.threads.iter().position(|thread| thread.agent == agent) else { return };
        let thread = &self.threads[k];
        let Some(turn) = thread.turns.last() else { return };
        let (_, cards) = thread::carded_in(&turn.answer);
        if cards.is_empty() {
            return;
        }
        self.proposed.push(Proposed { page: thread.page, glyphs: thread.glyphs, cards });
        self.read_deck();
        if self.open == Some(k) {
            self.close();
            out.push(Cmd::FocusField(KEYS.into()));
        }
    }
}
