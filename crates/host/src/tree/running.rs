//! An instance's plugin, running on a thread of its own: what happens is sent to it, and what it
//! answers ([`Answer`]: what it asks for, and how it is) comes back to be done on the window's
//! thread, so no plugin holds up the window or another plugin. What it saves comes with its
//! answer, when it asks to be saved. Reloaded, it's swapped on its thread too, after what it was
//! told before: what the one before answered is then dropped.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

use tau_protocol::{Cmd, Flags, Msg, Plugin, Step};
use tau_sdk::outbox::Outbox;

pub type Shared = Arc<Mutex<Box<dyn Plugin + Send>>>;

/// `plugin`, told what it's told with `outbox` the current one: what it sends from a thread of
/// its own comes through that (`tau_sdk::outbox`).
pub fn posted(plugin: Box<dyn Plugin + Send>, outbox: Outbox) -> Box<dyn Plugin + Send> {
    Box::new(Posted { plugin, outbox })
}

struct Posted {
    plugin: Box<dyn Plugin + Send>,
    outbox: Outbox,
}

impl Plugin for Posted {
    fn name(&self) -> &str {
        self.plugin.name()
    }

    fn init(&mut self, flags: Flags, now: u64) -> Step {
        tau_sdk::outbox::with(&self.outbox, || self.plugin.init(flags, now))
    }

    fn update(&mut self, msg: Msg, now: u64) -> Step {
        tau_sdk::outbox::with(&self.outbox, || self.plugin.update(msg, now))
    }

    fn save(&self) -> Option<serde_json::Value> {
        self.plugin.save()
    }

    fn skipped(&mut self) -> Vec<String> {
        self.plugin.skipped()
    }
}

/// What it's told: to start, or what happened.
pub enum Input {
    Init(Flags),
    Update(Msg),
}

/// What a plugin answered, told some inputs.
pub struct Answer {
    /// Its steps, each with the input it answered.
    pub steps: Vec<(u64, Step)>,
    /// What it saves, if it asked to be saved.
    pub saved: Option<Option<serde_json::Value>>,
    /// The last input it had been told: what it asked for is of the world as it was then.
    pub told: u64,
    /// How many times it had been swapped.
    pub swaps: u64,
    pub skipped: Vec<String>,
}

enum Order {
    Tell(u64, Input),
    Swap(Box<dyn Plugin + Send>),
}

pub struct Runner {
    plugin: Shared,
    name: String,
    /// Its thread; none, and it's told at once, on the caller's (the manager's, and in tests).
    thread: Option<Sender<Order>>,
    /// How many inputs it's been sent, and how many times it's been swapped.
    sent: u64,
    swaps: u64,
}

impl Runner {
    /// `plugin`, on a thread of its own: its answers are given to `answered`.
    pub fn thread(plugin: Box<dyn Plugin + Send>, answered: impl Fn(Answer) -> bool + Send + 'static) -> Self {
        let name = plugin.name().to_string();
        let plugin: Shared = Arc::new(Mutex::new(plugin));
        let (send, receive) = channel();
        let running = plugin.clone();
        std::thread::Builder::new().name(format!("tau-plugin-{name}")).spawn(move || run(&running, &receive, &answered)).expect("a thread for a plugin");
        Self { plugin, name, thread: Some(send), sent: 0, swaps: 0 }
    }

    pub fn inline(plugin: Box<dyn Plugin + Send>) -> Self {
        let name = plugin.name().to_string();
        Self { plugin: Arc::new(Mutex::new(plugin)), name, thread: None, sent: 0, swaps: 0 }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Tell it `input`, the `sent`th: answered later on its thread, or now if it has none.
    pub fn tell(&mut self, input: Input) -> (u64, Option<Answer>) {
        self.sent += 1;
        let answer = match &self.thread {
            Some(thread) => {
                thread.send(Order::Tell(self.sent, input)).ok();
                None
            }
            None => Some(answer(&mut **locked(&self.plugin), vec![(self.sent, input)], self.swaps)),
        };
        (self.sent, answer)
    }

    /// It's `plugin` from now on, once what it's been told is answered.
    pub fn swap(&mut self, plugin: Box<dyn Plugin + Send>) {
        self.name = plugin.name().to_string();
        self.swaps += 1;
        match &self.thread {
            Some(thread) => drop(thread.send(Order::Swap(plugin))),
            None => *locked(&self.plugin) = plugin,
        }
    }

    /// Whether `answer` is of the plugin it is now.
    pub fn current(&self, answer: &Answer) -> bool {
        answer.swaps == self.swaps
    }
}

fn locked(plugin: &Shared) -> MutexGuard<'_, Box<dyn Plugin + Send>> {
    plugin.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run(plugin: &Shared, receive: &Receiver<Order>, answered: &impl Fn(Answer) -> bool) {
    let mut swaps = 0;
    while let Ok(first) = receive.recv() {
        let mut inputs = vec![];
        for order in std::iter::once(first).chain(receive.try_iter()) {
            match order {
                Order::Tell(n, input) => inputs.push((n, input)),
                Order::Swap(new) => {
                    if !inputs.is_empty() && !answered(answer(&mut **locked(plugin), std::mem::take(&mut inputs), swaps)) {
                        return;
                    }
                    *locked(plugin) = new;
                    swaps += 1;
                }
            }
        }
        if !inputs.is_empty() && !answered(answer(&mut **locked(plugin), inputs, swaps)) {
            break;
        }
    }
}

/// What `plugin` answers, told `inputs`, each with its number.
pub fn answer(plugin: &mut (dyn Plugin + Send), inputs: Vec<(u64, Input)>, swaps: u64) -> Answer {
    let told = inputs.last().map_or(0, |(n, _)| *n);
    let now = crate::now();
    let steps: Vec<(u64, Step)> = inputs
        .into_iter()
        .map(|(n, input)| {
            let step = match input {
                Input::Init(flags) => plugin.init(flags, now),
                Input::Update(msg) => plugin.update(msg, now),
            };
            (n, step)
        })
        .collect();
    let saved = steps.iter().any(|(_, step)| step.cmds.contains(&Cmd::Save)).then(|| plugin.save());
    Answer { steps, saved, told, swaps, skipped: plugin.skipped() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tau_protocol::View;

    struct Echo;

    impl Plugin for Echo {
        fn name(&self) -> &str {
            "echo"
        }

        fn init(&mut self, _: Flags, _: u64) -> Step {
            Step { cmds: vec![], view: Some(View::default()) }
        }

        fn update(&mut self, msg: Msg, _: u64) -> Step {
            match msg {
                Msg::Pressed(what) => Step { cmds: vec![Cmd::Copy(what)], view: None },
                _ => Step::default(),
            }
        }

        fn save(&self) -> Option<serde_json::Value> {
            None
        }
    }

    #[test]
    fn what_a_batch_asks_for_is_of_the_input_it_answered() {
        let pressed = |what: &str| Input::Update(Msg::Pressed(what.into()));
        let answer = answer(&mut Echo, vec![(4, pressed("a")), (5, Input::Update(Msg::Closing)), (6, pressed("b"))], 0);
        let asked: Vec<(u64, &Vec<Cmd>)> = answer.steps.iter().map(|(n, step)| (*n, &step.cmds)).collect();
        assert_eq!(asked, [(4, &vec![Cmd::Copy("a".into())]), (5, &vec![]), (6, &vec![Cmd::Copy("b".into())])]);
        assert_eq!(answer.told, 6);
    }
}
