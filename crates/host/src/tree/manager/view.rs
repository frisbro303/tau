use tau_protocol::{Color, Node, div, text};

use super::Manager;
use super::lists::ROWS;

impl Manager {
    /// The one shown, what's asked of the user and the bar under it; over them, a list, if one's
    /// open.
    pub(super) fn layout(&self) -> Node {
        let Some(id) = self.order.first() else { return text("").into() };
        let session = div().grow().child(tau_sdk::child(id)).child(Node::Questions).child(self.bar(id));
        let Some(list) = &self.list else { return session.into() };
        let rows = self.rows();
        let from = list.picked.saturating_sub(ROWS - 1);
        let mut over = div().pad(8, 8).gap(2).width(520).fill(Color::Surface).border(Color::Border).round(6).shadow().size(13).float(40);
        if list.finding {
            over = over.child(Node::Field { id: "find".into(), placeholder: "Find a session…".into() });
        }
        if list.commands {
            over = over.child(Node::Field { id: "command".into(), placeholder: "Do…".into() });
        }
        over = over.children(rows.iter().enumerate().skip(from).take(ROWS).map(|(ix, row)| {
            let line = div().row().gap(12).center().child(text(row.description.clone()).grow()).child(text(row.about.clone()).color(Color::Dim));
            div().child(line).fill((ix == list.picked).then_some(Color::User)).pad(8, 3).round(3).press(format!("pick:{ix}"))
        }));
        if rows.is_empty() {
            over = over.child(text(if list.commands { "No command matches." } else { "No session matches." }).color(Color::Dim));
        }
        session.child(over).into()
    }

    pub(super) fn notice(&self, id: &str) -> Option<&str> {
        self.presence(id)?.notice.as_deref().filter(|notice| !notice.trim().is_empty())
    }

    /// The sessions not shown: those in sight, the last used first, then those out of it.
    pub(super) fn others(&self) -> Vec<String> {
        let hidden = self.sessions.iter().map(|session| &session.id).filter(|id| !self.order.contains(id));
        self.order.iter().skip(1).chain(hidden).cloned().collect()
    }

    pub(super) fn waits(&self, id: &str) -> bool {
        self.get(id).is_some_and(|o| o.waiting) || self.notice(id).is_some()
    }

    pub(super) fn waiting_for(&self, id: &str) -> Option<String> {
        let o = self.get(id)?;
        Some(match self.notice(id) {
            Some(notice) => format!("{}: {}", shortened(&o.description, 24), shortened(notice, 48)),
            None => format!("{} waiting", shortened(&o.description, 24)),
        })
    }

    pub(super) fn bar(&self, id: &str) -> Node {
        let row =
            div().row().gap(12).center().children(self.status()).child(div().grow()).children(self.presence(id).and_then(|presence| presence.status.clone()));
        div().child(row).fill(Color::Surface).pad(16, 4).into()
    }

    /// How the others are getting on: how many are open and working, and which are waiting.
    pub(super) fn status(&self) -> Vec<Node> {
        let mut out = vec![];
        if self.order.len() > 1 {
            let working = self.open.iter().filter(|o| o.working && self.order.contains(&o.id)).count();
            let said = if working > 0 { format!("{} sessions · {working} working", self.order.len()) } else { format!("{} sessions", self.order.len()) };
            out.push(text(said).color(Color::Dim).into());
        }
        let waiting: Vec<String> = self.others().iter().filter(|id| self.waits(id)).filter_map(|id| self.waiting_for(id)).collect();
        if let Some(said) = waiting_said(&waiting) {
            let line = div().row().gap(5).center().child(text("●").color(Color::Accent)).child(text(said).color(Color::Muted));
            out.push(div().child(line).press("waiting").into());
        }
        out
    }
}

pub(super) fn waiting_said(waiting: &[String]) -> Option<String> {
    match waiting {
        [] => None,
        [one] => Some(one.clone()),
        many => Some(format!("{} waiting", many.len())),
    }
}

/// `said` in at most `most` letters, cut at a word where it can be.
fn shortened(said: &str, most: usize) -> String {
    let said = said.trim();
    if said.chars().count() <= most {
        return said.to_string();
    }
    let head: String = said.chars().take(most).collect();
    let head = match head.rfind(' ') {
        Some(at) if at > 0 => &head[..at],
        _ => &head,
    };
    format!("{}…", head.trim_end_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation()))
}
