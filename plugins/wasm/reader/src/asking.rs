//! Threads: a passage asked about, its model's answers, kept beside it.

use tau_protocol::{AgentId, Cmd, Heard, calls};

use crate::thread::{self, Thread, Turn};
use crate::{ASK, DOTS, DOTS_EVERY, Reader, Removed, block, overlaps};

impl Reader {
    pub(crate) fn new_agent(&mut self) -> AgentId {
        let used = self.threads.iter().map(|thread| thread.agent).chain(self.making.iter().map(|making| making.agent));
        self.agents = used.max().unwrap_or(0).max(self.agents) + 1;
        self.agents
    }

    pub(crate) fn start(&mut self, out: &mut Vec<Cmd>) {
        let Some((page, from, to)) = self.selection.take() else { return };
        match self.threads.iter().position(|thread| thread.page == page && thread.glyphs == (from, to)) {
            Some(k) => self.show(k),
            None => {
                self.drop_empty();
                let agent = self.new_agent();
                self.threads.push(Thread { agent, page, glyphs: (from, to), ..Thread::default() });
                self.open = Some(self.threads.len() - 1);
                self.opened += 1;
            }
        }
        out.push(Cmd::FocusField(ASK.into()));
    }

    pub(crate) fn hit(&self, page: usize, glyph: usize) -> Option<usize> {
        self.threads.iter().position(|thread| thread.page == page && overlaps(thread.glyphs, (glyph, glyph + 1)))
    }

    pub(crate) fn show(&mut self, k: usize) {
        if self.open != Some(k) {
            let keep = self.threads.get(k).map(|thread| thread.agent);
            self.drop_empty();
            self.open = keep.and_then(|agent| self.threads.iter().position(|thread| thread.agent == agent));
            self.opened += 1;
        }
    }

    pub(crate) fn close(&mut self) {
        self.drop_empty();
        self.open = None;
    }

    fn drop_empty(&mut self) {
        let Some(k) = self.open else { return };
        if self.threads[k].turns.is_empty() && !self.working.contains(&self.threads[k].agent) {
            self.threads.remove(k);
            self.open = None;
        }
    }

    pub(crate) fn delete(&mut self, k: usize, out: &mut Vec<Cmd>) {
        let agent = self.threads[k].agent;
        if self.working.contains(&agent) {
            out.push(tau_sdk::send(calls::agent::Cancel { agent }));
            self.working.retain(|a| *a != agent);
        }
        let thread = self.threads.remove(k);
        if !thread.turns.is_empty() {
            self.removed.push(Removed::Thread(k, thread));
        }
        self.open = match self.open {
            Some(open) if open == k => None,
            Some(open) if open > k => Some(open - 1),
            open => open,
        };
        out.push(Cmd::Save);
    }

    pub(crate) fn undo(&mut self, out: &mut Vec<Cmd>) {
        let Some(removed) = self.removed.pop() else { return };
        match removed {
            Removed::Thread(k, thread) => {
                self.drop_empty();
                let k = k.min(self.threads.len());
                let (page, glyphs) = (thread.page, thread.glyphs);
                self.threads.insert(k, Thread { forgotten: true, ..thread });
                self.open = match self.open {
                    Some(open) if open >= k => Some(open + 1),
                    open => open,
                };
                let on = &self.pages[page.min(self.pages.len().saturating_sub(1))];
                let y = on.boxes(glyphs.0..glyphs.1).first().map_or(0., |b| b.y);
                out.push(Cmd::Reveal { block: block(page), at: y / on.height.max(1.) });
            }
            Removed::Highlight(k, mark) => self.highlights.insert(k.min(self.highlights.len()), mark),
        }
        out.push(Cmd::Save);
    }

    pub(crate) fn send(&mut self, text: String, out: &mut Vec<Cmd>) {
        let text = text.trim().to_string();
        let Some(k) = self.open else { return };
        if text.is_empty() {
            return;
        }
        let agent = self.threads[k].agent;
        if self.working.contains(&agent) {
            self.wait = true;
            return;
        }
        self.wait = false;
        out.push(Cmd::SetField { id: ASK.into(), text: String::new() });
        let thread = &self.threads[k];
        let prompt = if thread.turns.is_empty() || thread.forgotten {
            let name = self.path.as_deref().unwrap_or("the PDF");
            let words = self.pages[thread.page].words(thread.glyphs.0..thread.glyphs.1);
            let asked = thread::asked(thread.page + 1, &words, &thread::said(&thread.turns), &text);
            format!("{}\n\n{asked}", thread::whole(&self.pages, name))
        } else {
            text.clone()
        };
        self.threads[k].turns.push(Turn { asked: text, answer: String::new() });
        self.threads[k].forgotten = false;
        self.working.push(agent);
        self.tick(out);
        self.failed = None;
        out.push(tau_sdk::send(calls::agent::Run { agent, prompt }));
    }

    pub(crate) fn tick(&mut self, out: &mut Vec<Cmd>) {
        if !self.ticking {
            self.ticking = true;
            out.push(Cmd::Wake { after: DOTS_EVERY, tag: DOTS.into() });
        }
    }

    pub(crate) fn ticked(&mut self, out: &mut Vec<Cmd>) {
        self.ticking = false;
        self.dots = (self.dots + 1) % 3;
        if !self.working.is_empty() {
            self.tick(out);
        }
    }

    pub(crate) fn heard(&mut self, agent: AgentId, heard: Heard, out: &mut Vec<Cmd>) {
        if let Some(k) = self.making.iter().position(|making| making.agent == agent) {
            match heard {
                Heard::Text(more) => self.making[k].reply.push_str(&more),
                Heard::Error(why) => self.failed = Some(why),
                Heard::Done { .. } => {
                    self.working.retain(|a| *a != agent);
                    let making = self.making.remove(k);
                    self.made(making, out);
                }
                _ => {}
            }
            return;
        }
        let thread = self.threads.iter_mut().find(|thread| thread.agent == agent);
        match heard {
            Heard::Text(more) => {
                if let Some(turn) = thread.and_then(|thread| thread.turns.last_mut()) {
                    turn.answer.push_str(&more);
                }
            }
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } => {
                self.working.retain(|a| *a != agent);
                out.push(Cmd::Save);
                self.thread_carded(agent, out);
            }
            _ => {}
        }
    }

    pub(crate) fn reveal_thread(&self, out: &mut Vec<Cmd>) {
        let Some(thread) = self.open.and_then(|k| self.threads.get(k)) else { return };
        let on = &self.pages[thread.page];
        let y = on.boxes(thread.glyphs.0..thread.glyphs.1).first().map_or(0., |b| b.y);
        out.push(Cmd::Reveal { block: block(thread.page), at: y / on.height.max(1.) });
    }
}
