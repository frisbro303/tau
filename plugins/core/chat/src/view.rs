use tau_protocol::{Color, Div, Node, div, size, text};

use super::items::Item;
use super::{Chat, MOST_LISTED, Mode, PROMPT, shown_name, source};

const IDLE_PLACEHOLDER: &str = "Ask tau… (Enter to send, ⇧Enter new line, !command to run it yourself, ⌘⇧P for commands)";

const WORKING_PLACEHOLDER: &str = "Steer tau… (Enter: at its next step · ⌥Enter: after this turn · ⌘Enter: now · Esc: stop)";

pub(super) const ASKING_PLACEHOLDER: &str = "Enter or y: allow · n, or type why then Enter: refuse · Esc: stop";

impl Chat {
    /// The conversation; under it what's waiting, and the prompt.
    pub(super) fn layout(&self) -> Node {
        // The mathematical tau, as on the icon.
        let empty = text("\u{1D70F}").color(Color::Dim).size(44).into();
        let placeholder = match (self.working, &self.context) {
            (true, _) if !self.asking.is_empty() => ASKING_PLACEHOLDER,
            (true, _) => WORKING_PLACEHOLDER,
            (false, Some(_)) => "Ask about it: it's been told what you're looking at",
            (false, None) => IDLE_PLACEHOLDER,
        };
        let footer = div()
            .fill(Color::Surface)
            .pad(16, 12)
            .gap(8)
            .rule(if self.working { Color::Accent } else { Color::Border })
            .children(self.asked())
            .children(self.waiting())
            .children(self.jobs_panel())
            .children(self.completion_list())
            .child(Node::Field { id: PROMPT.into(), placeholder: placeholder.into() });
        div().grow().child(Node::Blocks { empty: Some(Box::new(empty)) }).child(footer).into()
    }

    pub(super) fn jobs_panel(&self) -> Option<Div> {
        let list = self.job_list.as_ref()?;
        let button = |label: &str, press: String, color: Color| div().child(text(label)).press(press).pad(8, 0).round(3).color(color).hover(Color::User);
        let running = list.iter().filter(|job| job.ended.is_none()).count();
        let head = div()
            .row()
            .gap(12)
            .center()
            .child(text("Background jobs").bold().color(Color::Muted))
            .child(div().grow())
            .children((running > 1).then(|| button("kill all", "jobs-kill-all".into(), Color::Danger)))
            .child(button("×", "jobs-close".into(), Color::Dim));
        let rows = list.iter().rev().map(|job| {
            let command = job.command.lines().next().unwrap_or_default().to_string();
            let state: Node = match &job.ended {
                None => div().row().child(text("running ").color(Color::Accent)).child(Node::Clock { since: self.now.saturating_sub(job.secs * 1000) }).into(),
                Some(ended) => text(ended.clone()).color(Color::Dim).into(),
            };
            let shown = self.job_output.as_ref().is_some_and(|(id, _)| *id == job.id);
            let row = div()
                .row()
                .gap(12)
                .center()
                .child(text(job.id.to_string()).mono().color(Color::Dim).width(20))
                .child(div().width(110).child(state))
                .child(text(command).mono().color(Color::Foreground).grow().style(|s| s.min_width = Some(tau_protocol::Length::of(0.))))
                .child(button(if shown { "hide output" } else { "output" }, format!("job-output:{}", job.id), Color::Accent))
                .children(job.ended.is_none().then(|| button("kill", format!("job-kill:{}", job.id), Color::Danger)));
            let output = self.job_output.as_ref().filter(|(id, _)| *id == job.id).map(|(_, said)| {
                let said = if said.trim().is_empty() { "(no output yet)".to_string() } else { said.clone() };
                div()
                    .pad(10, 6)
                    .round(4)
                    .fill(Color::Background)
                    .child(text(said).mono().color(Color::Muted))
                    .style(|s| (s.max_height, s.overflow_y) = (Some(tau_protocol::Length::Rem(14.)), Some(tau_protocol::Overflow::Bottom)))
                    .id(format!("job-output:{}", job.id))
            });
            div().gap(6).child(row).children(output)
        });
        let empty = list.is_empty().then(|| text("No background jobs in this session.").color(Color::Dim));
        Some(div().gap(8).size(size::SMALL).child(head).children(empty).children(rows))
    }

    pub(super) fn completion_list(&self) -> Option<Div> {
        let completions = self.completions.as_ref()?;
        let start = completions.picked.map_or(0, |ix| ix / MOST_LISTED * MOST_LISTED);
        let shown: Vec<&str> = completions.options.iter().skip(start).take(MOST_LISTED).map(|option| shown_name(option)).collect();
        let more = completions.options.len() - start - shown.len();
        let picked = completions.picked.map(|ix| ix - start);
        Some(div().size(size::SMALL).child(Node::Typst { source: source::choices(&shown, picked, more), whole: true }))
    }

    pub(super) fn asked(&self) -> Option<Div> {
        let asking = self.asking.front()?;
        let (call, name) = (&asking.call, &asking.name);
        let summary = self.items.iter().rev().find_map(|item| match item {
            Item::Tool(tool) if tool.id == *call => Some(tool.summary.clone()),
            _ => None,
        });
        let more = match self.asking.len() - 1 {
            0 => String::new(),
            n => format!(" (and {n} more)"),
        };
        let button = |label: &str, press: &str| div().child(text(label)).press(press).pad(8, 0).round(3).color(Color::Accent).hover(Color::User);
        if let Some((front, back)) = card(&asking.input) {
            let side = |body: &str| Node::Typst {
                source: format!(
                    "#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#align(center, box(align(left)[\n{}\n]))",
                    body.trim()
                ),
                whole: true,
            };
            let card = div()
                .gap(10)
                .pad(16, 12)
                .round(6)
                .fill(Color::Background)
                .border(Color::Border)
                .child(side(&front))
                .child(div().rule(Color::Border))
                .child(side(&back));
            let row = div()
                .row()
                .gap(12)
                .center()
                .size(size::SMALL)
                .child(text(format!("Add this flashcard?{more}")).color(Color::Accent).grow())
                .child(button("add", "allow"))
                .child(button("discard", "refuse"));
            return Some(div().gap(8).child(card).child(row));
        }
        Some(
            div()
                .row()
                .gap(12)
                .center()
                .size(size::SMALL)
                .child(text(format!("run {name}?{more}")).color(Color::Accent).width(120))
                .child(text(summary.unwrap_or_default()).color(Color::Muted).grow())
                .child(button("allow", "allow"))
                .child(button("refuse", "refuse")),
        )
    }

    /// What's waiting: steers (at the model's next step), then follow-ups (each a turn, in order).
    pub(super) fn waiting(&self) -> Vec<Div> {
        let row = |label: String, said: &str, send: String, withdraw: String| {
            let button = |label: &str, press| div().child(text(label)).press(press).pad(8, 0).round(3).color(Color::Accent).hover(Color::User);
            div()
                .row()
                .gap(12)
                .center()
                .size(size::SMALL)
                .child(text(label).color(Color::Dim).width(76))
                .child(text(said).color(Color::Muted).grow())
                .child(button("send now", send))
                .child(button("×", withdraw))
        };
        let steers = self.queued.iter().enumerate().map(|(ix, text)| row("next step".into(), text, "send".into(), format!("unsteer:{ix}")));
        let followups = self.followups.iter().enumerate().map(|(ix, text)| row(format!("queued {}", ix + 1), text, format!("send:{ix}"), format!("drop:{ix}")));
        steers.chain(followups).collect()
    }

    pub(super) fn status(&self) -> Node {
        let jobs = (self.jobs > 0).then(|| {
            let said = text(format!("{} job{} running", self.jobs, if self.jobs == 1 { "" } else { "s" })).color(Color::Accent);
            div().child(said).press("do:jobs").pad(4, 0).round(3).hover(Color::User).into()
        });
        let status: Option<Node> = match (self.working, self.usage) {
            (true, _) if self.stopping.is_some() => Some(text("stopping…").into()),
            (true, _) if self.thinking => Some(div().row().child(text("thinking… ")).child(Node::Clock { since: self.turn_started }).into()),
            (true, _) => Some(div().row().child(text("working… ")).child(Node::Clock { since: self.turn_started }).into()),
            (false, Some((context, written))) => Some(text(format!("context {} · written {}", tokens(context), tokens(written))).into()),
            (false, None) => None,
        };
        let mode = match self.mode {
            Mode::Auto => text("auto").into(),
            Mode::Manual => text(if self.reads_pass { "manual · reads pass" } else { "manual" }).color(Color::Accent).into(),
        };
        div()
            .row()
            .gap(12)
            .size(size::SMALL)
            .color(Color::Dim)
            .children([Some(mode), jobs, status, Some(text(self.model.clone()).into())].into_iter().flatten())
            .into()
    }
}

/// A count of tokens, short: 850, 12.3k, 1.2M.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{:.1}k", n as f64 / 1000.),
        100_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn card(input: &str) -> Option<(String, String)> {
    let input: serde_json::Value = serde_json::from_str(input).ok()?;
    Some((input["front"].as_str()?.to_string(), input["back"].as_str()?.to_string()))
}
