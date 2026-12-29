//! ⌘F finds and steps through what's found, ⌘⌥F replaces it, one at a time or all; ⌘L goes
//! to a line.

use tau_protocol::Cmd;

use crate::{Editor, find};

impl Editor {
    pub(crate) fn found(&self) -> Vec<std::ops::Range<usize>> {
        match (&self.seek, self.buffers.get(self.current)) {
            (Some(seek), Some(buffer)) if seek.kind == find::Kind::Find => find::found(&buffer.text, &seek.typed),
            _ => vec![],
        }
    }

    pub(crate) fn seek(&mut self, kind: find::Kind, out: &mut Vec<Cmd>) {
        let buffer = self.buffer();
        let (from, to) = (buffer.selected.0.min(buffer.selected.1), buffer.selected.0.max(buffer.selected.1));
        let picked = buffer.text.get(from..to).filter(|picked| !picked.is_empty() && !picked.contains('\n')).map(str::to_string);
        let typed = match (kind, picked, &self.seek) {
            (find::Kind::Find, Some(picked), _) => picked,
            (_, _, Some(seek)) if seek.kind == kind => seek.typed.clone(),
            _ => String::new(),
        };
        let seek = find::Seek { kind, typed: typed.clone(), current: None, replacing: None };
        out.extend([Cmd::SetField { id: seek.field().into(), text: typed }, Cmd::FocusField(seek.field().into())]);
        self.seek = Some(seek);
        if kind == find::Kind::Find {
            let found = self.found();
            if let Some(seek) = &mut self.seek {
                seek.current = found.iter().position(|hit| hit.start == from).or_else(|| find::first_from(&found, from));
            }
        }
    }

    pub(crate) fn sought(&mut self, typed: String, out: &mut Vec<Cmd>) {
        let Some(seek) = &mut self.seek else { return };
        if seek.typed == typed {
            return;
        }
        seek.typed = typed;
        if seek.kind != find::Kind::Find {
            return;
        }
        let found = self.found();
        let selected = self.buffer().selected;
        let current = find::first_from(&found, selected.0.min(selected.1));
        self.go_to(current, &found, out);
    }

    pub(crate) fn next(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let found = self.found();
        let current = find::step(&found, self.seek.as_ref().and_then(|seek| seek.current), forward);
        self.go_to(current, &found, out);
    }

    fn go_to(&mut self, current: Option<usize>, found: &[std::ops::Range<usize>], out: &mut Vec<Cmd>) {
        if let Some(seek) = &mut self.seek {
            seek.current = current;
        }
        if let Some(hit) = current.and_then(|ix| found.get(ix)) {
            let buffer = self.buffer_mut();
            buffer.selected = (hit.start, hit.end);
            out.push(Cmd::Select { id: buffer.field(), from: hit.start, to: hit.end });
        }
    }

    /// The match found now replaced, and on to the next.
    pub(crate) fn replace_one(&mut self, out: &mut Vec<Cmd>) {
        let found = self.found();
        let Some(with) = self.seek.as_ref().and_then(|seek| seek.replacing.clone()) else { return };
        let Some(hit) = self.seek.as_ref().and_then(|seek| seek.current).and_then(|ix| found.get(ix)).cloned() else { return };
        let buffer = self.buffer_mut();
        out.push(Cmd::Edit { id: buffer.field(), from: hit.start, to: hit.end, text: with.clone() });
        buffer.typed(hit.start, hit.end, &with);
        let found = self.found();
        let next = find::first_from(&found, hit.start + with.len());
        self.go_to(next, &found, out);
    }

    /// Every match replaced, as one change.
    pub(crate) fn replace_all(&mut self, out: &mut Vec<Cmd>) {
        let found = self.found();
        let Some(with) = self.seek.as_ref().and_then(|seek| seek.replacing.clone()) else { return };
        let (Some(first), Some(last)) = (found.first().cloned(), found.last().cloned()) else { return };
        let buffer = self.buffer_mut();
        let mut text = String::new();
        let mut from = first.start;
        for hit in &found {
            text.push_str(&buffer.text[from..hit.start]);
            text.push_str(&with);
            from = hit.end;
        }
        out.push(Cmd::Edit { id: buffer.field(), from: first.start, to: last.end, text: text.clone() });
        buffer.typed(first.start, last.end, &text);
        if let Some(seek) = &mut self.seek {
            seek.current = None;
        }
    }

    pub(crate) fn close_seek(&mut self, out: &mut Vec<Cmd>) {
        self.seek = None;
        if let Some(buffer) = self.buffers.get(self.current) {
            out.push(Cmd::FocusField(buffer.field()));
        }
    }
}
