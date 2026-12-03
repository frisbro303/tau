//! The window: the conversation so far, the prompt under it, and a status bar.
//! The agent runs on a thread of its own; its events come back over a channel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use gpui::{AnyElement, App, Context, Entity, FontWeight, KeyBinding, ScrollHandle, SharedString, Subscription, Window, actions, div, prelude::*, px};
use tau_agent::{Agent, Event, api};

use crate::theme::{Theme, theme};
use crate::ui::text_field::{TextField, TextFieldEvent};

actions!(chat, [Stop]);

/// A tool's output, folded, shows this many lines.
const FOLDED_LINES: usize = 8;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Stop, Some("Chat"))]);
}

enum Item {
    User(String),
    Assistant(String),
    Tool { id: String, name: String, summary: String, output: Option<(String, bool)>, open: bool },
    Error(String),
    Note(String),
}

pub struct Chat {
    /// None without an API key.
    agent: Option<Arc<Mutex<Agent>>>,
    model: String,
    cwd: PathBuf,
    items: Vec<Item>,
    input: Entity<TextField>,
    /// While a turn runs: what stops it.
    working: Option<Arc<AtomicBool>>,
    scroll: ScrollHandle,
    /// Tokens in the context, and written in all.
    usage: Option<(u64, u64)>,
    _subscription: Subscription,
}

impl Chat {
    pub fn new(cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = std::env::var("TAU_MODEL").unwrap_or_else(|_| tau_agent::DEFAULT_MODEL.to_string());
        let input = cx.new(|cx| TextField::new("", "Ask tau… (Enter to send, Esc to stop, /clear to start over)", cx));
        input.read(cx).focus(window);
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextFieldEvent::Submit => this.submit(cx),
            TextFieldEvent::Cancel => this.stop(cx),
            _ => {}
        });
        // Under the user's Claude login, through the Agent SDK; with TAU_BACKEND=api, an API key.
        let mut items = vec![];
        let agent = if std::env::var("TAU_BACKEND").as_deref() == Ok("api") {
            let agent = api::key().map(|key| Agent::with_api(api::Client::new(&key, &model), cwd.clone()));
            if agent.is_none() {
                items.push(Item::Error("No API key: set ANTHROPIC_API_KEY, or leave TAU_BACKEND unset to use your Claude login.".into()));
            }
            agent
        } else {
            Some(Agent::with_login(&model, cwd.clone()))
        };
        let agent = agent.map(|agent| Arc::new(Mutex::new(agent)));
        Self { agent, model, cwd, items, input, working: None, scroll: ScrollHandle::new(), usage: None, _subscription: subscription }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.working.is_some() {
            return;
        }
        self.input.update(cx, |field, cx| field.set_text("", cx));
        if text == "/clear" {
            if let Some(agent) = &self.agent {
                agent.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            self.items.clear();
            self.usage = None;
            self.items.push(Item::Note("Started over.".into()));
            return cx.notify();
        }
        let Some(agent) = self.agent.clone() else { return };
        self.items.push(Item::User(text.clone()));
        self.scroll.scroll_to_bottom();

        let cancel = Arc::new(AtomicBool::new(false));
        self.working = Some(cancel.clone());
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
        std::thread::spawn(move || {
            let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
            agent.run(&text, &cancel, &mut |event| drop(tx.unbounded_send(event)));
        });
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                // One redraw for everything that's come in.
                let mut events = vec![event];
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                let alive = this.update(cx, |this, cx| this.apply(events, cx)).is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.working {
            cancel.store(true, Ordering::SeqCst);
            cx.notify();
        }
    }

    fn apply(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        // Keep following the end, unless the user has scrolled up.
        let following = -self.scroll.offset().y >= self.scroll.max_offset().height - px(40.);
        for event in events {
            match event {
                Event::Text(text) => match self.items.last_mut() {
                    Some(Item::Assistant(said)) => said.push_str(&text),
                    _ => self.items.push(Item::Assistant(text)),
                },
                Event::ToolCall { id, name, summary } => self.items.push(Item::Tool { id, name, summary, output: None, open: false }),
                Event::ToolResult { id, output, error } => {
                    if let Some(Item::Tool { output: slot, .. }) = self.items.iter_mut().rev().find(|item| matches!(item, Item::Tool { id: i, .. } if *i == id))
                    {
                        *slot = Some((output, error));
                    }
                }
                Event::Usage { context, written } => self.usage = Some((context, written)),
                Event::Error(message) => self.items.push(Item::Error(message)),
                Event::Done => {
                    if self.working.take().is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
                        self.items.push(Item::Note("Stopped.".into()));
                    }
                }
            }
        }
        if following {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(Item::Tool { open, .. }) = self.items.get_mut(ix) {
            *open = !*open;
            cx.notify();
        }
    }

    fn render_item(&self, ix: usize, item: &Item, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        match item {
            Item::User(text) => div().px_3().py_2().rounded_md().bg(theme.raised).child(text.clone()).into_any_element(),
            Item::Assistant(text) => div().px_1().child(text.trim().to_string()).into_any_element(),
            Item::Error(text) => div().px_1().text_color(theme.danger).child(text.clone()).into_any_element(),
            Item::Note(text) => div().px_1().text_sm().text_color(theme.muted_foreground).child(text.clone()).into_any_element(),
            Item::Tool { name, summary, output, open, .. } => {
                let (mark, color) = match output {
                    None => ("…", theme.muted_foreground),
                    Some((_, false)) => ("✓", theme.success),
                    Some((_, true)) => ("✗", theme.danger),
                };
                let header = div()
                    .flex()
                    .gap_2()
                    .child(div().text_color(color).child(mark))
                    .child(div().font_weight(FontWeight::BOLD).text_color(theme.accent).child(name.clone()))
                    .child(div().flex_1().text_color(theme.foreground).child(first_line(summary)));
                let body = output.as_ref().filter(|(out, _)| !out.is_empty()).map(|(out, error)| {
                    let lines: Vec<&str> = out.lines().collect();
                    let shown = if *open || lines.len() <= FOLDED_LINES { out.clone() } else { lines[..FOLDED_LINES].join("\n") };
                    let more = (!*open && lines.len() > FOLDED_LINES)
                        .then(|| div().text_color(theme.muted_foreground).child(format!("… {} more lines (click to show)", lines.len() - FOLDED_LINES)));
                    div()
                        .mt_1()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(theme.raised)
                        .text_color(if *error { theme.danger } else { theme.muted_foreground })
                        .child(shown)
                        .children(more)
                });
                div()
                    .id(("tool", ix))
                    .px_1()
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

fn first_line(text: &str) -> SharedString {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() { format!("{first} …").into() } else { first.to_string().into() }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        let items: Vec<AnyElement> = (0..self.items.len()).map(|ix| self.render_item(ix, &self.items[ix], &theme, cx)).collect();
        let status = match (&self.working, self.usage) {
            (Some(cancel), _) if cancel.load(Ordering::SeqCst) => "stopping…".to_string(),
            (Some(_), _) => "working… (Esc to stop)".to_string(),
            (None, Some((context, written))) => format!("context {}k · written {}k", context / 1000, written / 1000),
            (None, None) => String::new(),
        };
        div()
            .key_context("Chat")
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.stop(cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(14.))
            .child(div().id("transcript").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).p_4().flex().flex_col().gap_3().children(items))
            .child(div().border_t_1().border_color(theme.border).bg(theme.surface).px_4().py_3().child(self.input.clone()))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_4()
                    .py_1()
                    .bg(theme.surface)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(self.cwd.display().to_string())
                    .child(div().flex().gap_3().child(status).child(self.model.clone())),
            )
    }
}
