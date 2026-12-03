//! The window: the conversation so far, the prompt under it, and a status bar.
//! The agent runs on a thread of its own; its events come back over a channel.
//!
//! While it works, what's typed waits, in a queue shown over the prompt:
//! - Enter steers: the message is handed over at the model's next step (with the result
//!   of the tool it called); what's not been when the turn ends is the next turn.
//! - ⌥Enter follows up: the message waits for the turn to end, and is a turn of its
//!   own; follow-ups go one after another, in order.
//! - ⌘Enter (or "send now" on a waiting message) interrupts the turn to send at once;
//!   "×" takes a message out of the queue.
//! - Esc stops the turn, and gives back everything waiting, into the prompt.
//!
//! A background job finishing is told to the model as a steer is; if it's idle, that
//! starts a turn.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use gpui::AnimationExt as _;
use gpui::{AnyElement, App, Context, Entity, FontWeight, Hsla, KeyBinding, ScrollHandle, SharedString, Subscription, Window, actions, div, img, prelude::*};
use tau_agent::{Agent, Event, inbox, jobs};

use crate::theme::{Theme, theme};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::zoom::px;

actions!(chat, [Stop, CopySelected]);

/// When notices are counted from: each one's animation is told apart by when it began.
static NOTICES_SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// A tool's output, folded, shows this many lines.
const FOLDED_LINES: usize = 8;
const IDLE_PLACEHOLDER: &str = "Ask tau… (Enter to send, / for commands)";
const WORKING_PLACEHOLDER: &str = "Steer tau… (Enter: at its next step · ⌥Enter: after this turn · ⌘Enter: now · Esc: stop)";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Stop, Some("Chat")), KeyBinding::new("cmd-c", CopySelected, Some("Chat"))]);
}

enum Item {
    User(String),
    /// What the model said, in Typst; `slot` names it for the typesetter.
    Assistant {
        text: String,
        slot: u64,
    },
    Tool {
        id: String,
        name: String,
        summary: String,
        output: Option<(String, bool)>,
        open: bool,
    },
    Error(String),
    Note(String),
}

/// What happens to what's still queued when the turn ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterTurn {
    /// It's sent: the turn ended, or was interrupted to send now.
    Send,
    /// It goes back in the prompt: the user stopped the turn.
    GiveBack,
}

pub struct Chat {
    /// None without a way to reach Claude.
    agent: Option<Arc<Mutex<Agent>>>,
    model: String,
    /// The project.
    cwd: PathBuf,
    items: Vec<Item>,
    /// Replies so far: the next one's slot.
    slots: u64,
    /// Which of the commands suggested for what's typed is picked.
    suggested: usize,
    /// The commands' list was closed (Esc), until what's typed changes.
    dismissed: bool,
    /// The models the login can use: what `/model` takes.
    models: Vec<tau_agent::Model>,
    input: Entity<TextField>,
    /// While a turn runs: what stops it.
    working: Option<Arc<AtomicBool>>,
    after: AfterTurn,
    /// What the user wrote while it works, not yet handed over (the inbox has them too).
    queued: Vec<String>,
    /// Follow-ups (⌥Enter): turns of their own, after this one, in order.
    followups: std::collections::VecDeque<String>,
    scroll: ScrollHandle,
    /// Tokens in the context, and written in all.
    usage: Option<(u64, u64)>,
    _subscription: Subscription,
}

impl Chat {
    pub fn new(cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextField::new("", IDLE_PLACEHOLDER, cx));
        input.read(cx).focus(window);
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextFieldEvent::Submit => this.submit(false, cx),
            TextFieldEvent::SubmitNow => this.submit(true, cx),
            TextFieldEvent::SubmitLater => this.follow_up(cx),
            // Esc: closes the commands' list if it's open; else stops.
            TextFieldEvent::Cancel if !this.suggestions(cx).is_empty() => {
                this.dismissed = true;
                cx.notify();
            }
            TextFieldEvent::Cancel => this.stop(cx),
            TextFieldEvent::Changed => {
                this.suggested = 0;
                this.dismissed = false;
                cx.notify();
            }
            TextFieldEvent::Up => this.move_suggestion(-1, cx),
            TextFieldEvent::Down => this.move_suggestion(1, cx),
            TextFieldEvent::Complete => drop(this.complete(cx)),
        });
        // Every provider there is; turns go to the default model, or TAU_MODEL's, once the list's in.
        let items = vec![];
        let agent = Agent::new(cwd.clone());
        let model = agent.model();
        let agent = Some(Arc::new(Mutex::new(agent)));

        // The models every provider has, asked for while the window opens.
        if let Some(agent) = agent.clone() {
            let (tx, rx) = futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
                let models = agent.models();
                let wanted = std::env::var("TAU_MODEL").ok().map(|m| agent.set_model(&m));
                drop(tx.send((models, agent.model(), wanted)));
            });
            cx.spawn(async move |this, cx| {
                if let Ok((models, model, wanted)) = rx.await {
                    this.update(cx, |this, cx| {
                        this.models = models;
                        this.model = model;
                        if let Some(Err(why)) = wanted {
                            this.items.push(Item::Error(format!("TAU_MODEL: {why}")));
                        }
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }

        // A selection made with shift held goes into the prompt, where the cursor is.
        let chat = cx.entity().downgrade();
        let field = input.clone();
        crate::pick::on_into_prompt(move |text, window, cx| {
            field.update(cx, |field, cx| field.insert(&text, cx));
            field.read(cx).focus(window);
            chat.update(cx, |_, cx| cx.notify()).ok();
        });

        // Background jobs finishing: told here as well as to the model.
        let (finished_tx, mut finished_rx) = futures::channel::mpsc::unbounded::<jobs::Job>();
        jobs::on_finished(move |job| drop(finished_tx.unbounded_send(job.clone())));
        cx.spawn(async move |this, cx| {
            while let Some(job) = finished_rx.next().await {
                if this.update(cx, |this, cx| this.job_finished(job, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            agent,
            model,
            cwd,
            items,
            slots: 0,
            suggested: 0,
            dismissed: false,
            models: vec![],
            input,
            working: None,
            after: AfterTurn::Send,
            queued: vec![],
            followups: Default::default(),
            scroll: ScrollHandle::new(),
            usage: None,
            _subscription: subscription,
        }
    }

    /// Enter (`now`: ⌘Enter): send, or while it works, queue (and with `now`, interrupt to send).
    fn submit(&mut self, now: bool, cx: &mut Context<Self>) {
        // A command half typed: Enter completes it, and runs it if that's all it needs.
        let typed = self.input.read(cx).text().to_string();
        if let Some(picked) = self.suggestions(cx).into_iter().nth(self.suggested)
            && picked.text.trim() != typed.trim()
        {
            self.complete(cx);
            if !picked.complete {
                return cx.notify();
            }
        }
        let text = self.input.read(cx).expanded().trim().to_string();
        self.input.update(cx, |field, cx| field.set_text("", cx));
        if self.working.is_some() {
            if !text.is_empty() {
                inbox::steer(text.clone());
                self.queued.push(text);
            }
            if now && !self.queued.is_empty() {
                self.interrupt(AfterTurn::Send, cx);
            }
            return cx.notify();
        }
        if text.is_empty() {
            return;
        }
        if let Some((name, arg)) = crate::commands::parse(&text) {
            return self.run_command(name, &arg, cx);
        }
        self.start_turn(text, cx);
    }

    /// The commands suggested for what's typed: only while idle (working, what's typed steers).
    fn suggestions(&self, cx: &App) -> Vec<crate::commands::Suggestion> {
        if self.working.is_some() || self.dismissed {
            return vec![];
        }
        crate::commands::suggestions(self.input.read(cx).text(), &self.models)
    }

    fn move_suggestion(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.suggested = (self.suggested as isize + by).rem_euclid(count as isize) as usize;
            cx.notify();
        }
    }

    /// Tab: what's typed becomes the picked suggestion. Whether there was one to take.
    fn complete(&mut self, cx: &mut Context<Self>) -> Option<crate::commands::Suggestion> {
        let picked = self.suggestions(cx).into_iter().nth(self.suggested)?;
        self.input.update(cx, |field, cx| field.set_text(picked.text.clone(), cx));
        self.suggested = 0;
        Some(picked)
    }

    fn run_command(&mut self, name: &str, arg: &str, cx: &mut Context<Self>) {
        let note = match name {
            "clear" => {
                if let Some(agent) = &self.agent {
                    agent.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
                self.items.clear();
                crate::pick::forget();
                self.usage = None;
                "Started over.".to_string()
            }
            "copy" => match self.items.iter().rev().find_map(|item| if let Item::Assistant { text, .. } = item { Some(text.clone()) } else { None }) {
                Some(text) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    "Copied the last reply's source.".to_string()
                }
                None => "There's no reply to copy yet.".to_string(),
            },
            "jobs" => match tau_agent::tools::run("jobs", &serde_json::json!({ "action": "list" }), std::path::Path::new("/"), &AtomicBool::new(false)) {
                Ok(list) | Err(list) => list,
            },
            "model" if arg.is_empty() => {
                let others: Vec<String> = self.models.iter().map(|m| m.full()).collect();
                format!("The model is {}. There are: {}.", self.model, others.join(", "))
            }
            "model" => match self.agent.as_ref().map(|agent| agent.lock().unwrap_or_else(|e| e.into_inner()).set_model(arg)) {
                Some(Ok(model)) => {
                    self.model = model.clone();
                    format!("Going on with {model}.")
                }
                Some(Err(why)) => format!("Couldn't switch: {why}."),
                None => "There's no agent.".into(),
            },
            _ => return,
        };
        self.items.push(Item::Note(note));
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// A turn with `prompt` (empty: only what's in the inbox, a job's end, say).
    fn start_turn(&mut self, prompt: String, cx: &mut Context<Self>) {
        let Some(agent) = self.agent.clone() else { return };
        if !prompt.is_empty() {
            self.items.push(Item::User(prompt.clone()));
        }
        self.scroll.scroll_to_bottom();
        self.after = AfterTurn::Send;
        let cancel = Arc::new(AtomicBool::new(false));
        self.working = Some(cancel.clone());
        self.input.update(cx, |field, cx| field.set_placeholder(WORKING_PLACEHOLDER, cx));

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
        std::thread::spawn(move || {
            let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
            agent.run(&prompt, &cancel, &mut |event| drop(tx.unbounded_send(event)));
        });
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                // One redraw for everything that's come in.
                let mut events = vec![event];
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                if this.update(cx, |this, cx| this.apply(events, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// ⌥Enter: a turn of its own once this one's done (now, if none is running).
    fn follow_up(&mut self, cx: &mut Context<Self>) {
        if self.working.is_none() {
            return self.submit(false, cx);
        }
        let text = self.input.read(cx).expanded().trim().to_string();
        if !text.is_empty() {
            self.input.update(cx, |field, cx| field.set_text("", cx));
            self.followups.push_back(text);
            cx.notify();
        }
    }

    /// "×": a waiting message out of the queue (a steer, or the `ix`th follow-up).
    fn withdraw(&mut self, steer: Option<String>, followup: Option<usize>, cx: &mut Context<Self>) {
        if let Some(text) = steer
            && inbox::withdraw(&text)
        {
            self.queued.retain(|q| *q != text);
        }
        if let Some(ix) = followup {
            self.followups.remove(ix);
        }
        cx.notify();
    }

    /// "send now" on a follow-up: it goes first, and the turn's interrupted for it.
    fn send_followup_now(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(text) = self.followups.remove(ix) {
            inbox::steer(text.clone());
            self.queued.push(text);
            self.send_now(cx);
        }
    }

    /// Esc: stop, and give back what was queued.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.interrupt(AfterTurn::GiveBack, cx);
    }

    fn interrupt(&mut self, after: AfterTurn, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.working {
            cancel.store(true, Ordering::SeqCst);
            self.after = after;
            cx.notify();
        }
    }

    /// Send what's queued now: "send now" on a queued message.
    fn send_now(&mut self, cx: &mut Context<Self>) {
        self.interrupt(AfterTurn::Send, cx);
    }

    fn job_finished(&mut self, job: jobs::Job, cx: &mut Context<Self>) {
        let command = job.command.lines().next().unwrap_or_default().to_string();
        self.items.push(Item::Note(format!("Background job {} finished ({}): {command}", job.id, job.ended.unwrap_or_default())));
        // Idle, the model hears of it now; working, at its next step.
        if self.working.is_none() {
            self.start_turn(String::new(), cx);
        }
        cx.notify();
    }

    fn apply(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        // Keep following the end, unless the user has scrolled up.
        let following = -self.scroll.offset().y >= self.scroll.max_offset().height - px(40.);
        for event in events {
            match event {
                Event::Text(text) => match self.items.last_mut() {
                    Some(Item::Assistant { text: said, .. }) => said.push_str(&text),
                    _ => {
                        self.slots += 1;
                        self.items.push(Item::Assistant { text, slot: self.slots });
                    }
                },
                Event::Steered(said) => {
                    for text in said {
                        if let Some(ix) = self.queued.iter().position(|q| *q == text) {
                            self.queued.remove(ix);
                        }
                        self.items.push(Item::User(text));
                    }
                }
                Event::ToolCall { id, name, summary } => self.items.push(Item::Tool { id, name, summary, output: None, open: false }),
                Event::ToolResult { id, output, error } => {
                    if let Some(Item::Tool { output: slot, .. }) = self.items.iter_mut().rev().find(|item| matches!(item, Item::Tool { id: i, .. } if *i == id))
                    {
                        *slot = Some((output, error));
                    }
                }
                Event::Usage { context, written } => self.usage = Some((context, written)),
                Event::Error(message) => self.items.push(Item::Error(message)),
                Event::Done => self.turn_ended(cx),
            }
        }
        if following {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn turn_ended(&mut self, cx: &mut Context<Self>) {
        let stopped = self.working.take().is_some_and(|cancel| cancel.load(Ordering::SeqCst));
        self.input.update(cx, |field, cx| field.set_placeholder(IDLE_PLACEHOLDER, cx));
        let left = inbox::take_back();
        self.queued.clear();
        if stopped && self.after == AfterTurn::GiveBack {
            self.items.push(Item::Note("Stopped.".into()));
            // Everything waiting goes back in the prompt, steers and follow-ups alike.
            let waiting: Vec<String> = left.into_iter().chain(self.followups.drain(..)).collect();
            if !waiting.is_empty() {
                let typed = self.input.read(cx).text().to_string();
                let back = waiting.into_iter().chain((!typed.is_empty()).then_some(typed)).collect::<Vec<_>>().join(" ");
                self.input.update(cx, |field, cx| field.set_text(back, cx));
            }
            return;
        }
        if stopped {
            self.items.push(Item::Note("Interrupted.".into()));
        }
        // What steered and wasn't handed over goes first; then the next follow-up.
        if !left.is_empty() {
            self.start_turn(left.join("\n\n"), cx);
        } else if let Some(next) = self.followups.pop_front() {
            self.start_turn(next, cx);
        }
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(Item::Tool { open, .. }) = self.items.get_mut(ix) {
            *open = !*open;
            cx.notify();
        }
    }

    fn render_item(&self, ix: usize, item: &Item, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match item {
            Item::User(text) => div().px_3().py_2().rounded_md().bg(theme.user_message).child(text.clone()).into_any_element(),
            Item::Assistant { text, slot } => {
                let streaming = self.working.is_some() && ix + 1 == self.items.len();
                self.render_reply(*slot, text, streaming, theme, window)
            }
            Item::Error(text) => div().px_1().text_color(theme.danger).child(text.clone()).into_any_element(),
            Item::Note(text) => div().px_1().text_sm().text_color(theme.dim).child(text.clone()).into_any_element(),
            Item::Tool { name, summary, output, open, .. } => {
                let bg: Hsla = match output {
                    None => theme.tool_pending,
                    Some((_, false)) => theme.tool_success,
                    Some((_, true)) => theme.tool_error,
                };
                let header = div()
                    .flex()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).text_color(theme.foreground).child(name.clone()))
                    .child(div().flex_1().text_color(theme.accent).child(first_line(summary)));
                let body = output.as_ref().filter(|(out, _)| !out.is_empty()).map(|(out, _)| {
                    let lines: Vec<&str> = out.lines().collect();
                    let shown = if *open || lines.len() <= FOLDED_LINES { out.clone() } else { lines[..FOLDED_LINES].join("\n") };
                    let more = (!*open && lines.len() > FOLDED_LINES)
                        .then(|| div().text_color(theme.dim).child(format!("… {} more lines (click to show)", lines.len() - FOLDED_LINES)));
                    div().mt_1().text_color(theme.muted_foreground).child(shown).children(more)
                });
                div()
                    .id(("tool", ix))
                    .px_3()
                    .py_2()
                    .bg(bg)
                    .font_family(theme.mono_font.clone())
                    .text_size(px(12.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx)))
                    .child(header)
                    .children(body)
                    .into_any_element()
            }
        }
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

impl Chat {
    /// What an empty conversation shows: what tau is, where, on what, and how it's used.
    fn welcome(&self, theme: &Theme) -> impl IntoElement {
        let home = std::env::var("HOME").unwrap_or_default();
        let folder = self.cwd.display().to_string();
        let folder = match folder.strip_prefix(&home) {
            Some(rest) if !home.is_empty() => format!("~{rest}"),
            _ => folder,
        };
        let hint = |keys: &'static str, what: &'static str| {
            div()
                .flex()
                .gap_3()
                .child(div().w(px(110.)).flex_none().text_right().font_family(theme.mono_font.clone()).text_color(theme.accent).child(keys))
                .child(div().text_color(theme.muted_foreground).child(what))
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(18.))
            .child(div().text_size(px(64.)).line_height(px(64.)).text_color(theme.accent).child("τ"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(div().text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD).child(folder))
                    .child(div().text_sm().text_color(theme.dim).child(self.model.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .text_sm()
                    .child(hint("Enter", "send"))
                    .child(hint("/", "commands: /model, /clear, /copy, /jobs"))
                    .child(hint("⌥Enter", "queue a message while it works"))
                    .child(hint("Esc", "stop"))
                    .child(hint("⇧-select", "quote a reply into the prompt")),
            )
    }

    /// A reply, typeset: as much as is, then what's come since as it is, and if it
    /// didn't compile, its source and why.
    fn render_reply(&self, slot: u64, text: &str, streaming: bool, theme: &Theme, window: &Window) -> AnyElement {
        // The transcript's width, inside its padding and the reply's.
        let zoom = crate::zoom::get();
        let width = f32::from(window.viewport_size().width) - (2. * 16. + 2. * 4.) * zoom;
        let blocks = crate::typeset::reply(&slot.to_string(), text, streaming, width, window.scale_factor(), zoom, theme);
        let pieces = blocks.into_iter().enumerate().map(|(i, shown)| match shown {
            crate::typeset::Shown::Page(page) => div()
                .relative()
                .flex_none()
                .w(gpui::px(page.width))
                .h(gpui::px(page.height))
                .child(img(page.image).size_full())
                .child(crate::pick::overlay(slot * 10_000 + i as u64, page.glyphs, page.links, theme.link.opacity(0.35)))
                .into_any_element(),
            crate::typeset::Shown::Plain(text) => div().whitespace_normal().child(text).into_any_element(),
            crate::typeset::Shown::Failed(text, why) => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_family(theme.mono_font.clone()).text_size(px(12.)).text_color(theme.muted_foreground).child(text))
                .child(div().text_xs().text_color(theme.danger).child(format!("Couldn't typeset this: {why}")))
                .into_any_element(),
        });
        div().px_1().flex().flex_col().gap(px(10.)).children(pieces).into_any_element()
    }
}

fn first_line(text: &str) -> SharedString {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() { format!("{first} …").into() } else { first.to_string().into() }
}

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::zoom::apply(window);
        crate::pick::frame();
        let theme = theme(cx).clone();
        let items: Vec<AnyElement> = (0..self.items.len()).map(|ix| self.render_item(ix, &self.items[ix], &theme, window, cx)).collect();
        // What's waiting: steers (at the model's next step), then follow-ups (each a turn, in order).
        let waiting = self.queued.iter().map(|text| (text.clone(), None)).chain(self.followups.iter().enumerate().map(|(ix, text)| (text.clone(), Some(ix))));
        let queued: Vec<AnyElement> = waiting
            .enumerate()
            .map(|(row, (text, followup))| {
                let label = match followup {
                    None => "next step".to_string(),
                    Some(ix) => format!("queued {}", ix + 1),
                };
                let button = |id: &'static str, what: &'static str| {
                    div().id((id, row)).px_2().rounded_sm().text_color(theme.accent).cursor_pointer().hover(|style| style.bg(theme.user_message)).child(what)
                };
                let steer = followup.is_none().then(|| text.clone());
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .child(div().w(px(76.)).flex_none().text_color(theme.dim).child(label))
                    .child(div().flex_1().min_w_0().text_color(theme.muted_foreground).child(text))
                    .child(button("send-now", "send now").on_click(cx.listener(move |this, _, _, cx| match followup {
                        Some(ix) => this.send_followup_now(ix, cx),
                        None => this.send_now(cx),
                    })))
                    .child(button("withdraw", "×").on_click(cx.listener(move |this, _, _, cx| this.withdraw(steer.clone(), followup, cx))))
                    .into_any_element()
            })
            .collect();
        // The commands what's typed could be: the picked one marked; a click takes one.
        let suggestions: Vec<AnyElement> = self
            .suggestions(cx)
            .into_iter()
            .enumerate()
            .map(|(ix, suggestion)| {
                let picked = ix == self.suggested;
                div()
                    .id(("suggestion", ix))
                    .flex()
                    .gap_3()
                    .px_2()
                    .py(px(3.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(picked, |d| d.bg(theme.user_message))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.suggested = ix;
                        this.complete(cx);
                        this.input.read(cx).focus(window);
                    }))
                    .child(div().font_family(theme.mono_font.clone()).text_color(if picked { theme.foreground } else { theme.accent }).child(suggestion.label))
                    .child(div().text_color(theme.muted_foreground).child(suggestion.about))
                    .into_any_element()
            })
            .collect();
        let jobs_running = jobs::running();
        let status = match (&self.working, self.usage) {
            (Some(cancel), _) if cancel.load(Ordering::SeqCst) => "stopping…".to_string(),
            (Some(_), _) => "working…".to_string(),
            (None, Some((context, written))) => format!("context {} · written {}", tokens(context), tokens(written)),
            (None, None) => String::new(),
        };
        let jobs =
            (jobs_running > 0).then(|| div().text_color(theme.accent).child(format!("{jobs_running} job{} running", if jobs_running == 1 { "" } else { "s" })));
        // "Copied" (or "Added to prompt"), for a moment, where a selection was taken.
        // "Copied" (or "Added to prompt"): a small label in the conversation's corner,
        // there for a moment and fading out.
        let copied = crate::pick::notice().map(|(what, when, lasts)| {
            let started = when.duration_since(*NOTICES_SINCE.get_or_init(std::time::Instant::now)).as_millis() as usize;
            let left = lasts.saturating_sub(when.elapsed());
            div()
                .absolute()
                .bottom(px(10.))
                .right(px(18.))
                .px_2()
                .py(px(2.))
                .rounded_md()
                .bg(theme.foreground)
                .text_xs()
                .text_color(theme.background)
                .child(what)
                .with_animation(("notice", started), gpui::Animation::new(left), |label, done| {
                    // Held, then faded.
                    label.opacity(if done < 0.5 { 1. } else { 1. - (done - 0.5) / 0.5 })
                })
        });
        div()
            .key_context("Chat")
            .relative()
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.stop(cx)))
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, _| {
                if crate::pick::clear() {
                    window.refresh();
                }
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(14.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                        div()
                            .id("transcript")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(div().p_4().flex().flex_col().gap_3().children(items)),
                    )
                    .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
                    .children(self.items.is_empty().then(|| self.welcome(&theme)))
                    .children(copied),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(if self.working.is_some() { theme.accent } else { theme.border })
                    .bg(theme.surface)
                    .px_4()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(queued)
                    .children(suggestions)
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .px_4()
                    .py_1()
                    .bg(theme.surface)
                    .text_xs()
                    .text_color(theme.dim)
                    .child(div().flex().gap_3().children(jobs).child(status).child(self.model.clone())),
            )
    }
}
