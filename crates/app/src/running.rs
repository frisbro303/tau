//! A surface's plugin, running on a thread of its own: what happens is sent to it, and what it
//! asks for comes back ([`Answer`]) to be done on the window's thread, so no plugin holds up
//! the window or another plugin. What it saves comes with its answer, when it asks to be saved.
//! Reloaded, it's swapped on its thread too, after what it was told before: what the one
//! before answered is then dropped.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

use tau_protocol::{Effect, Event, Plugin};

pub type Shared = Arc<Mutex<Box<dyn Plugin + Send>>>;

/// What a plugin asked for, told some events.
pub struct Answer {
    /// What it asked for, each with the event it answered.
    pub effects: Vec<(u64, Effect)>,
    /// What it saves, if it asked to be saved.
    pub saved: Option<Option<String>>,
    /// The last event it had been told: what it asked for is of the world as it was then.
    pub told: u64,
    /// How many times it had been swapped.
    pub swaps: u64,
    pub skipped: Vec<String>,
}

enum Order {
    Tell(u64, Event),
    Swap(Box<dyn Plugin + Send>),
}

pub struct Runner {
    plugin: Shared,
    name: String,
    /// Its thread; none, and it's told what happens at once, on the caller's (in tests).
    thread: Option<Sender<Order>>,
    /// How many events it's been sent, and how many times it's been swapped.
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

    /// Tell it `event`, the `sent`th: answered later on its thread, or now if it has none.
    pub fn tell(&mut self, event: Event) -> (u64, Option<Answer>) {
        self.sent += 1;
        let answer = match &self.thread {
            Some(thread) => {
                thread.send(Order::Tell(self.sent, event)).ok();
                None
            }
            None => Some(answer(&mut **locked(&self.plugin), vec![(self.sent, event)], self.swaps)),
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
        let mut events = vec![];
        for order in std::iter::once(first).chain(receive.try_iter()) {
            match order {
                Order::Tell(n, event) => events.push((n, event)),
                Order::Swap(new) => {
                    if !events.is_empty() && !answered(answer(&mut **locked(plugin), std::mem::take(&mut events), swaps)) {
                        return;
                    }
                    *locked(plugin) = new;
                    swaps += 1;
                }
            }
        }
        if !events.is_empty() && !answered(answer(&mut **locked(plugin), events, swaps)) {
            break;
        }
    }
}

/// What `plugin` asks for, told `events`, each with its number.
pub fn answer(plugin: &mut (dyn Plugin + Send), events: Vec<(u64, Event)>, swaps: u64) -> Answer {
    let told = events.last().map_or(0, |(n, _)| *n);
    let mut effects = vec![];
    for (n, event) in events {
        effects.extend(plugin.handle(event, crate::nodes::now()).into_iter().map(|effect| (n, effect)));
    }
    let saved = effects.iter().any(|(_, effect)| matches!(effect, Effect::Save)).then(|| plugin.save());
    Answer { effects, saved, told, swaps, skipped: plugin.skipped() }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Plugin for Echo {
        fn name(&self) -> &str {
            "echo"
        }

        fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
            match event {
                Event::Pressed(what) => vec![Effect::Describe(what)],
                _ => vec![],
            }
        }

        fn save(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn what_a_batch_asks_for_is_of_the_event_it_answered() {
        let pressed = |what: &str| Event::Pressed(what.into());
        let answer = answer(&mut Echo, vec![(4, pressed("a")), (5, Event::Closing), (6, pressed("b"))], 0);
        assert_eq!(answer.effects, [(4, Effect::Describe("a".into())), (6, Effect::Describe("b".into()))]);
        assert_eq!(answer.told, 6);
    }
}
