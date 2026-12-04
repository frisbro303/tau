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
//!
//! The conversation doesn't scroll itself as the agent works: the user follows along,
//! and a "↓" says there's more. Tools' commands and output are typeset (bash's
//! highlighted) and selectable like replies, each with how long it ran. Files dropped
//! on the window go into the prompt as paths.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::AnimationExt as _;
use gpui::{AnyElement, App, Context, Entity, FontWeight, Hsla, KeyBinding, ScrollHandle, SharedString, Subscription, Window, actions, div, img, prelude::*};
use serde_json::{Value, json};
use tau_agent::session::Store;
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
    /// A tool the model called: typeset (and selectable) as blocks `slot`, like replies.
    Tool {
        id: String,
        name: String,
        summary: String,
        output: Option<(String, bool)>,
        open: bool,
        slot: u64,
        started: Instant,
        /// How long it ran, once it's done.
        took: Option<Duration>,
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
    /// Where conversations are saved, this one's number once it has been, and the
    /// others there are to resume: (number, what it was).
    store: Option<Store>,
    session: Option<u64>,
    sessions: Vec<(String, String)>,
    input: Entity<TextField>,
    /// While a turn runs: what stops it, and when it began.
    working: Option<Arc<AtomicBool>>,
    turn_started: Option<Instant>,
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
                // A command's being begun: other windows may have saved since.
                if matches!(this.input.read(cx).text(), "/" | "/resume ") {
                    this.list_sessions();
                }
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

        let mut chat = Self {
            store: Store::new(&cwd),
            session: None,
            sessions: vec![],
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
            turn_started: None,
            after: AfterTurn::Send,
            queued: vec![],
            followups: Default::default(),
            scroll: ScrollHandle::new(),
            usage: None,
            _subscription: subscription,
        };
        chat.list_sessions();
        chat
    }

    fn list_sessions(&mut self) {
        let Some(store) = &self.store else { return };
        let now = std::time::SystemTime::now();
        self.sessions = store
            .list()
            .into_iter()
            .filter(|s| Some(s.id) != self.session)
            .map(|s| (s.id.to_string(), format!("{} · {}", s.title, ago(now.duration_since(s.saved).unwrap_or_default()))))
            .collect();
    }

    /// Save the conversation, if anything's been said. Called between turns.
    fn save_session(&mut self) {
        let Some(title) = title(&self.items) else { return };
        let (Some(agent), Some(store)) = (&self.agent, &self.store) else { return };
        let agent = agent.lock().unwrap_or_else(|e| e.into_inner()).save();
        let session = json!({
            "title": title,
            "agent": agent,
            "usage": self.usage,
            "items": self.items.iter().map(save_item).collect::<Vec<_>>(),
        });
        let saved = match self.session {
            Some(id) => Ok(id),
            None => store.create(),
        }
        .and_then(|id| store.save(id, &session).map(|()| id));
        match saved {
            Ok(id) => self.session = Some(id),
            Err(e) => self.items.push(Item::Error(format!("Couldn't save the conversation: {e}"))),
        }
    }

    /// `/resume`: this conversation gives way to saved session `arg`.
    fn resume(&mut self, arg: &str) -> Result<(), String> {
        let id: u64 = arg.parse().map_err(|_| "say which: /resume and its number".to_string())?;
        let (Some(agent), Some(store)) = (&self.agent, &self.store) else { return Err("there's nowhere it's saved".into()) };
        let session = store.load(id)?;
        let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
        agent.restore(&session["agent"]);
        self.model = agent.model();
        drop(agent);
        crate::pick::forget();
        self.items.clear();
        for saved in session["items"].as_array().into_iter().flatten() {
            // Slots go on counting: what's typeset is kept by slot.
            self.slots += 1;
            self.items.extend(load_item(saved, self.slots));
        }
        self.usage = session["usage"][0].as_u64().zip(session["usage"][1].as_u64());
        self.session = Some(id);
        self.list_sessions();
        Ok(())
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
        crate::commands::suggestions(self.input.read(cx).text(), &self.models, &self.sessions)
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
                self.session = None;
                self.list_sessions();
                "Started over.".to_string()
            }
            "resume" => match self.resume(arg) {
                Ok(()) => {
                    self.scroll.scroll_to_bottom();
                    return cx.notify();
                }
                Err(why) => format!("Couldn't resume: {why}."),
            },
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
            "plugins" => match tau_agent::plugins::ready() {
                Some(loaded) => tau_agent::plugins::report(loaded),
                None => "The plugins are still loading.".into(),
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
        // What the user sends is shown; what comes of it, they scroll to.
        if !prompt.is_empty() {
            self.items.push(Item::User(prompt.clone()));
            self.scroll.scroll_to_bottom();
        }
        self.after = AfterTurn::Send;
        let cancel = Arc::new(AtomicBool::new(false));
        self.working = Some(cancel.clone());
        self.turn_started = Some(Instant::now());
        // The clocks (the turn's, and a running tool's) go on while it works.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    this.working.is_some()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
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

    /// What the agent did: added where it goes, without scrolling to it. The user follows
    /// along at their own pace (the "↓" says there's more).
    fn apply(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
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
                Event::ToolCall { id, name, summary } => {
                    self.slots += 1;
                    self.items.push(Item::Tool { id, name, summary, output: None, open: false, slot: self.slots, started: Instant::now(), took: None })
                }
                Event::ToolResult { id, output, error } => {
                    if let Some(Item::Tool { output: slot, started, took, .. }) =
                        self.items.iter_mut().rev().find(|item| matches!(item, Item::Tool { id: i, .. } if *i == id))
                    {
                        *slot = Some((output, error));
                        *took = Some(started.elapsed());
                    }
                }
                Event::Usage { context, written } => self.usage = Some((context, written)),
                Event::Error(message) => self.items.push(Item::Error(message)),
                Event::Done => self.turn_ended(cx),
            }
        }
        cx.notify();
    }

    fn turn_ended(&mut self, cx: &mut Context<Self>) {
        let stopped = self.working.take().is_some_and(|cancel| cancel.load(Ordering::SeqCst));
        self.turn_started = None;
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
            self.save_session();
            return;
        }
        if stopped {
            self.items.push(Item::Note("Interrupted.".into()));
        }
        // Before the next turn takes the agent.
        self.save_session();
        // What steered and wasn't handed over goes first; then the next follow-up.
        if !left.is_empty() {
            self.start_turn(left.join("\n\n"), cx);
        } else if let Some(next) = self.followups.pop_front() {
            self.start_turn(next, cx);
        }
    }

    /// Files, put in the prompt where the cursor is, as [`mention`] has them.
    fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let text = paths.iter().map(|p| mention(p, &self.cwd)).collect::<Vec<_>>().join(" ");
        let before = self.input.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        self.input.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        self.input.read(cx).focus(window);
        cx.notify();
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected().is_some() {
            return;
        }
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
            Item::Tool { name, summary, output, open, slot, started, took, .. } => {
                let bg: Hsla = match output {
                    None => theme.tool_pending,
                    Some((_, false)) => theme.tool_success,
                    Some((_, true)) => theme.tool_error,
                };
                let zoom = crate::zoom::get();
                // Inside the transcript's padding and the row's; the command also beside the
                // tool's name and its clock (Menlo's 12px figures are 7.22px wide).
                let row = f32::from(window.viewport_size().width) - (2. * 16. + 2. * 12.) * zoom;
                let beside = row - ((name.chars().count() + 9) as f32 * 7.23 + 16.) * zoom;
                let command = if *open { summary.to_string() } else { first_line(summary).to_string() };
                let lang = (name == "bash").then_some("bash");
                let shown = crate::typeset::code(&format!("tool{slot}-command"), &command, lang, theme.accent, beside, window, theme);
                let clock = took.unwrap_or_else(|| started.elapsed());
                let header = div()
                    .flex()
                    .gap_2()
                    .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(theme.foreground).child(name.clone()))
                    .child(div().flex_1().min_w_0().child(self.render_shown(slot * 10_000, shown, theme.accent, theme)))
                    .child(div().flex_none().text_color(theme.dim).child(elapsed(clock, took.is_some())));
                let body = output.as_ref().filter(|(out, _)| !out.is_empty()).map(|(out, _)| {
                    let lines: Vec<&str> = out.lines().collect();
                    let shown = if *open || lines.len() <= FOLDED_LINES { out.clone() } else { lines[..FOLDED_LINES].join("\n") };
                    let page = crate::typeset::code(&format!("tool{slot}-output"), &shown, None, theme.muted_foreground, row, window, theme);
                    let more = (!*open && lines.len() > FOLDED_LINES)
                        .then(|| div().text_color(theme.dim).child(format!("… {} more lines (click to show)", lines.len() - FOLDED_LINES)));
                    div().mt_1().child(self.render_shown(slot * 10_000 + 1, page, theme.muted_foreground, theme)).children(more)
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

/// What a conversation's listed as: the first thing the user said (or that was).
fn title(items: &[Item]) -> Option<String> {
    let said = items.iter().find_map(|item| if let Item::User(text) = item { Some(text) } else { None });
    let said = said.or_else(|| items.iter().find_map(|item| if let Item::Assistant { text, .. } = item { Some(text) } else { None }))?;
    Some(said.lines().next().unwrap_or_default().chars().take(60).collect())
}

/// An item, as it's saved.
fn save_item(item: &Item) -> Value {
    match item {
        Item::User(text) => json!({ "user": text }),
        Item::Assistant { text, .. } => json!({ "assistant": text }),
        Item::Tool { id, name, summary, output, took, .. } => {
            json!({ "tool": name, "id": id, "summary": summary, "output": output, "took_ms": took.map(|t| t.as_millis() as u64) })
        }
        Item::Error(text) => json!({ "error": text }),
        Item::Note(text) => json!({ "note": text }),
    }
}

/// A saved item, back, typeset as `slot`; none if it's not one.
fn load_item(saved: &Value, slot: u64) -> Option<Item> {
    let text = |key: &str| saved[key].as_str().map(str::to_string);
    if let Some(name) = text("tool") {
        let output = saved["output"][0].as_str().map(|out| (out.to_string(), saved["output"][1] == true));
        let took = Some(Duration::from_millis(saved["took_ms"].as_u64().unwrap_or(0)));
        return Some(Item::Tool { id: text("id")?, name, summary: text("summary")?, output, open: false, slot, started: Instant::now(), took });
    }
    text("user")
        .map(Item::User)
        .or_else(|| text("assistant").map(|text| Item::Assistant { text, slot }))
        .or_else(|| text("error").map(Item::Error))
        .or_else(|| text("note").map(Item::Note))
}

/// How long ago, roughly.
fn ago(time: Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{}m ago", s / 60),
        s @ 3600..86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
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
    /// What an empty conversation shows: a faint τ, and the project's name.
    fn welcome(&self, theme: &Theme) -> impl IntoElement {
        let name = self.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            // The mathematical tau, as on the icon.
            .child(div().font_family("STIX Two Math").text_size(px(44.)).line_height(px(48.)).text_color(theme.dim.opacity(0.5)).child("\u{1D70F}"))
            .child(div().text_sm().text_color(theme.dim).child(name))
    }

    /// A reply, typeset: as much as is, then what's come since as it is, and if it
    /// didn't compile, its source and why.
    fn render_reply(&self, slot: u64, text: &str, streaming: bool, theme: &Theme, window: &Window) -> AnyElement {
        // The transcript's width, inside its padding and the reply's.
        let zoom = crate::zoom::get();
        let width = f32::from(window.viewport_size().width) - (2. * 16. + 2. * 4.) * zoom;
        let blocks = crate::typeset::reply(&slot.to_string(), text, streaming, width, window.scale_factor(), zoom, theme);
        let pieces = blocks.into_iter().enumerate().map(|(i, shown)| self.render_shown(slot * 10_000 + i as u64, shown, theme.foreground, theme));
        div().px_1().flex().flex_col().gap(px(5.)).children(pieces).into_any_element()
    }

    /// A typeset block, selectable as block `id`; until it's typeset, its text in `color`.
    fn render_shown(&self, id: u64, shown: crate::typeset::Shown, color: Hsla, theme: &Theme) -> AnyElement {
        match shown {
            crate::typeset::Shown::Page(page) => div()
                .relative()
                .flex_none()
                .w(gpui::px(page.width))
                .h(gpui::px(page.height))
                .child(img(page.image).size_full())
                .child(crate::pick::overlay(id, page.glyphs, page.links, theme.link.opacity(0.35)))
                .into_any_element(),
            crate::typeset::Shown::Plain(text) => div().whitespace_normal().text_color(color).child(text).into_any_element(),
            crate::typeset::Shown::Failed(text, why) => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_family(theme.mono_font.clone()).text_size(px(12.)).text_color(theme.muted_foreground).child(text))
                .child(div().text_xs().text_color(theme.danger).child(format!("Couldn't typeset this: {why}")))
                .into_any_element(),
        }
    }
}

/// A file, as the prompt mentions it: from the project if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, cwd: &std::path::Path) -> String {
    let shown = path.strip_prefix(cwd).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

/// How long something's run: whole seconds while it runs, tenths once it's done (under a minute).
fn elapsed(time: Duration, done: bool) -> String {
    let secs = time.as_secs();
    match secs {
        0..60 if done => format!("{:.1}s", time.as_secs_f32()),
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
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
            (Some(_), _) => format!("working… {}", elapsed(self.turn_started.map(|t| t.elapsed()).unwrap_or_default(), false)),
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
        // Not following along: there's more below, a click away.
        let below = (!self.items.is_empty() && self.scroll.max_offset().height + self.scroll.offset().y > px(40.)).then(|| {
            div().absolute().bottom(px(10.)).left_0().w_full().flex().justify_center().child(
                div()
                    .id("more-below")
                    .px_3()
                    .py(px(2.))
                    .rounded_md()
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(if self.working.is_some() { theme.accent } else { theme.dim })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scroll.scroll_to_bottom();
                        cx.notify();
                    }))
                    .child("↓"),
            )
        });
        div()
            .key_context("Chat")
            .relative()
            // Files dropped on the window: their paths, into the prompt, for the agent to read.
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| this.attach(dropped.paths(), window, cx)))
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
                    .children(below)
                    .children(copied),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(if self.working.is_some() { theme.accent } else { theme.border })
                    .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| style.bg(theme.user_message))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_file_is_mentioned_from_the_project_and_quoted_if_need_be() {
        let cwd = std::path::Path::new("/work/tau");
        assert_eq!(mention(std::path::Path::new("/work/tau/src/main.rs"), cwd), "src/main.rs");
        assert_eq!(mention(std::path::Path::new("/tmp/My Shot.png"), cwd), "\"/tmp/My Shot.png\"");
        assert_eq!(mention(cwd, cwd), "/work/tau");
    }

    #[test]
    fn items_come_back_as_they_were_saved() {
        let items = [
            Item::User("fix it\nplease".into()),
            Item::Assistant { text: "*done*".into(), slot: 1 },
            Item::Tool {
                id: "1".into(),
                name: "bash".into(),
                summary: "ls".into(),
                output: Some(("a".into(), true)),
                open: false,
                slot: 2,
                started: Instant::now(),
                took: Some(Duration::from_millis(1500)),
            },
            Item::Error("no".into()),
            Item::Note("Stopped.".into()),
        ];
        let saved: Vec<Value> = items.iter().map(save_item).collect();
        let again: Vec<Value> = saved.iter().filter_map(|s| load_item(s, 9)).map(|item| save_item(&item)).collect();
        assert_eq!(saved, again);
        assert_eq!(title(&items).as_deref(), Some("fix it"));
        assert_eq!(title(&items[3..]), None, "nothing said: nothing to save");
    }

    #[test]
    fn time_is_whole_seconds_running_and_tenths_done() {
        assert_eq!(elapsed(Duration::from_millis(3700), false), "3s");
        assert_eq!(elapsed(Duration::from_millis(3700), true), "3.7s");
        assert_eq!(elapsed(Duration::from_secs(65), true), "1m 05s");
        assert_eq!(elapsed(Duration::from_secs(3720), false), "1h 02m");
    }
}
