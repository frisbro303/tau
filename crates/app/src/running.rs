//! A surface's plugin, running on a thread of its own: what happens is sent to it, and what it
//! asks for comes back ([`Answer`]) to be done on the window's thread, so no plugin holds up
//! the window or another plugin. What it paints comes with its answer, and so does what it
//! saves, when it asks to be saved. A plugin that's behind is told only where the pointer is
//! now, and how big its canvases are now, not each step on the way.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

use tau_protocol::{Effect, Event, Plugin, Pointer};

pub type Shared = Arc<Mutex<Box<dyn Plugin + Send>>>;

/// What a plugin asked for, told some events.
pub struct Answer {
    pub effects: Vec<Effect>,
    /// What each canvas it painted shows now.
    pub pixels: Vec<(String, Vec<u8>)>,
    /// What it saves, if it asked to be saved.
    pub saved: Option<Option<String>>,
    /// The last event it had been told: what it asked for is of the world as it was then.
    pub told: u64,
}

pub struct Runner {
    plugin: Shared,
    name: String,
    /// Its thread; none, and it's told what happens at once, on the caller's (in tests).
    thread: Option<Sender<(u64, Event)>>,
    /// How many events it's been sent.
    sent: u64,
}

impl Runner {
    /// `plugin`, on a thread of its own: its answers are given to `answered`.
    pub fn thread(plugin: Box<dyn Plugin + Send>, answered: impl Fn(Answer) -> bool + Send + 'static) -> Self {
        let name = plugin.name().to_string();
        let plugin: Shared = Arc::new(Mutex::new(plugin));
        let (send, receive) = channel();
        let running = plugin.clone();
        std::thread::Builder::new().name(format!("tau-plugin-{name}")).spawn(move || run(&running, &receive, &answered)).expect("a thread for a plugin");
        Self { plugin, name, thread: Some(send), sent: 0 }
    }

    pub fn inline(plugin: Box<dyn Plugin + Send>) -> Self {
        let name = plugin.name().to_string();
        Self { plugin: Arc::new(Mutex::new(plugin)), name, thread: None, sent: 0 }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Tell it `event`, the `sent`th: answered later on its thread, or now if it has none.
    pub fn tell(&mut self, event: Event) -> (u64, Option<Answer>) {
        self.sent += 1;
        let answer = match &self.thread {
            Some(thread) => {
                thread.send((self.sent, event)).ok();
                None
            }
            None => Some(answer(&mut **locked(&self.plugin), vec![event], self.sent)),
        };
        (self.sent, answer)
    }

    /// It's `plugin` from now on: what was saved of the one before is returned.
    pub fn swap(&mut self, plugin: Box<dyn Plugin + Send>) -> Option<String> {
        self.name = plugin.name().to_string();
        let mut running = locked(&self.plugin);
        let saved = running.save();
        *running = plugin;
        saved
    }
}

fn locked(plugin: &Shared) -> MutexGuard<'_, Box<dyn Plugin + Send>> {
    plugin.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run(plugin: &Shared, receive: &Receiver<(u64, Event)>, answered: &impl Fn(Answer) -> bool) {
    while let Ok(first) = receive.recv() {
        let mut events = vec![first];
        events.extend(receive.try_iter());
        let told = events.last().map_or(0, |(n, _)| *n);
        let answer = answer(&mut **locked(plugin), events.into_iter().map(|(_, event)| event).collect(), told);
        if !answered(answer) {
            break;
        }
    }
}

/// What `plugin` asks for, told `events` (the latest of each pointer's moves and canvas's sizes).
pub fn answer(plugin: &mut (dyn Plugin + Send), events: Vec<Event>, told: u64) -> Answer {
    let mut effects = vec![];
    for event in merged(events) {
        effects.extend(plugin.handle(event, crate::nodes::now()));
    }
    let mut painted: Vec<String> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Paint { canvas, .. } => Some(canvas.clone()),
            _ => None,
        })
        .collect();
    painted.sort();
    painted.dedup();
    let pixels = painted.into_iter().map(|canvas| (canvas.clone(), plugin.pixels(&canvas))).collect();
    let saved = effects.iter().any(|effect| matches!(effect, Effect::Save)).then(|| plugin.save());
    Answer { effects, pixels, saved, told }
}

/// `events`, but a pointer's move or a canvas's size that the next event says again.
fn merged(events: Vec<Event>) -> Vec<Event> {
    let again = |event: &Event, next: &Event| match (event, next) {
        (Event::Pointer { canvas, pointer: Pointer::Move, .. }, Event::Pointer { canvas: next, pointer: Pointer::Move, .. }) => canvas == next,
        (Event::Sized { canvas, .. }, Event::Sized { canvas: next, .. }) => canvas == next,
        _ => false,
    };
    let mut kept: Vec<Event> = Vec::with_capacity(events.len());
    for event in events {
        if kept.last().is_some_and(|last| again(last, &event)) {
            kept.pop();
        }
        kept.push(event);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_of_a_run_of_moves_or_sizes_is_told() {
        let at = |pointer, x| Event::Pointer { canvas: "c".into(), pointer, x, y: 0. };
        let sized = |width| Event::Sized { canvas: "c".into(), width, height: 1., scale: 2. };
        let events =
            vec![sized(1.), sized(2.), at(Pointer::Down, 0.), at(Pointer::Move, 1.), at(Pointer::Move, 2.), at(Pointer::Up, 2.), at(Pointer::Move, 3.)];
        assert_eq!(merged(events), vec![sized(2.), at(Pointer::Down, 0.), at(Pointer::Move, 2.), at(Pointer::Up, 2.), at(Pointer::Move, 3.)]);
    }
}
