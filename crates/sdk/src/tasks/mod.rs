//! Work that waits, written as `async`. A task waits for a command it uses ([`uses`], [`call`],
//! [`stream`]), a while ([`sleep`]), its turn to go on ([`yield_now`], so what's long lets the
//! rest through), or, in a plugin built into tau, work on a thread of its own ([`blocking`]) and
//! what threads send ([`channel`]). An app starts one in `init` or `update`: as the answer to
//! one of its commands ([`answer`]), or with what's to be done with what it comes to ([`spawn`],
//! its `then` run as if in `update`, with the app). On the way, it can hand the app something
//! ([`tell`]). A task's handle dropped, it's stopped, and the calls it was waiting on with it.
//!
//! Tasks are run by the app's [`Runtime`](crate::Runtime), with the messages it's told, on no
//! thread of their own (wasm has none): a `Use` is answered by a `Reply`, a turn's a `Wake`
//! that comes behind what's already waiting. Neither is the app told.

mod calls;
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
mod threads;
mod time;

use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll, Waker};

use serde_json::Value;
use tau_protocol::calls::Streams;
use tau_protocol::{Cmd, Error, Msg, Part};

pub use calls::{Stream, answer_call, call, stream, uses, uses_within};
#[cfg(not(target_arch = "wasm32"))]
pub use threads::{Receiver, Sender, answer_blocking, answer_call_blocking, blocking, channel, each};
pub use time::{sleep, yield_now};

/// What's done with the app: once a task's done, or as it tells it something.
type Then = Box<dyn FnOnce(&mut dyn Any) -> Vec<Cmd> + Send>;
type Work = Pin<Box<dyn Future<Output = Then> + Send>>;

/// The calls tasks make are numbered from here: an app's own are below, the runtime's agents' above.
const CALLS: u64 = 1 << 61;
/// The tag of a task's turn to go on: `<TURN><task>`.
const TURN: &str = "tau-sdk:turn:";
/// The tag of a sleep's end: `<SLEPT><task>:<sleep>`.
const SLEPT: &str = "tau-sdk:slept:";

/// The tasks of one app.
#[derive(Default)]
pub(crate) struct Tasks {
    next: u64,
    calls: u64,
    sleeps: u64,
    work: HashMap<u64, Running>,
    /// Those that can go on, in turn.
    ready: Vec<u64>,
    /// What tasks ask for, to be sent.
    out: Vec<Cmd>,
    /// What tasks hand the app, to be done with it.
    told: Vec<Then>,
    /// The task being run.
    running: Option<u64>,
    /// What's come of the calls tasks are waiting on: said last, or, of those streamed, each
    /// part not yet taken (none, the end).
    answered: HashMap<u64, Result<Value, Error>>,
    streamed: HashMap<u64, VecDeque<Option<Value>>>,
    /// The sleeps that are over.
    slept: HashSet<u64>,
}

struct Running {
    /// None while it's being run.
    work: Option<Work>,
    /// The calls it's waiting on.
    using: Vec<u64>,
    /// The call to one of the app's commands it answers, if it does.
    answers: Option<u64>,
}

pub(crate) type Shared = Arc<Mutex<Tasks>>;

thread_local! {
    static CURRENT: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn lock(tasks: &Shared) -> MutexGuard<'_, Tasks> {
    tasks.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tasks of the app being told something on this thread.
fn current() -> Shared {
    current_if().expect("tasks are started from an app's init or update, as tau runs it")
}

fn current_if() -> Option<Shared> {
    CURRENT.with(|current| current.borrow().clone())
}

/// `told`, with `tasks` the current ones.
pub(crate) fn with<R>(tasks: &Shared, told: impl FnOnce() -> R) -> R {
    let had = CURRENT.with(|current| current.replace(Some(tasks.clone())));
    let said = told();
    CURRENT.with(|current| current.replace(had));
    said
}

/// The task being run, and its tasks.
fn running() -> Option<(Shared, u64)> {
    let shared = current_if()?;
    let id = lock(&shared).running?;
    Some((shared, id))
}

/// A task: dropped, it's stopped.
pub struct Task {
    id: u64,
    tasks: Weak<Mutex<Tasks>>,
}

impl Task {
    /// Left to go on till it's done, with nothing to stop it.
    pub fn detach(self) {
        std::mem::forget(self);
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if let Some(tasks) = self.tasks.upgrade() {
            lock(&tasks).stop(self.id);
        }
    }
}

impl std::fmt::Debug for Task {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Task({})", self.id)
    }
}

fn start(work: Work, answers: Option<u64>) -> Task {
    let shared = current();
    let mut tasks = lock(&shared);
    tasks.next += 1;
    let id = tasks.next;
    tasks.work.insert(id, Running { work: Some(work), using: vec![], answers });
    tasks.ready.push(id);
    Task { id, tasks: Arc::downgrade(&shared) }
}

/// What's done with app `A`, as a [`Then`].
fn with_app<A: 'static>(done: impl FnOnce(&mut A) -> Vec<Cmd> + Send + 'static) -> Then {
    Box::new(move |app: &mut dyn Any| app.downcast_mut::<A>().map(done).unwrap_or_default())
}

/// `work` started: what it comes to is given `then`, with the app, as if in `update`.
pub fn spawn<A: 'static, T: Send + 'static>(work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(&mut A, T) -> Vec<Cmd> + Send + 'static) -> Task {
    let work = async move {
        let done = work.await;
        with_app(move |app: &mut A| then(app, done))
    };
    start(Box::pin(work), None)
}

/// What a task comes to, given the app and what it asks for to add to: for [`spawn`].
pub fn then<A, T>(done: impl FnOnce(&mut A, T, &mut Vec<Cmd>) + Send + 'static) -> impl FnOnce(&mut A, T) -> Vec<Cmd> + Send + 'static {
    move |app: &mut A, said: T| {
        let mut out = vec![];
        done(app, said, &mut out);
        out
    }
}

/// `call`, a use of one of the app's commands, answered with what `work` comes to: stopped if
/// the call's given up on.
pub fn answer(call: u64, work: impl Future<Output = Result<Value, Error>> + Send + 'static) {
    let work = async move {
        let said = work.await;
        Box::new(move |_: &mut dyn Any| vec![crate::done(call, said)]) as Then
    };
    start(Box::pin(work), Some(call)).detach();
}

/// What the call of `C` the running task answers says before it's done: a part.
pub fn data<C: Streams>(part: &C::Part) {
    let Some((shared, id)) = running() else { return };
    let Ok(value) = serde_json::to_value(part) else { return };
    let mut tasks = lock(&shared);
    if let Some(call) = tasks.work.get(&id).and_then(|running| running.answers) {
        tasks.out.push(Cmd::Reply { call, part: Part::Data(value) });
    }
}

/// The app handed `told`, from the running task, as if in `update`: once the task's waiting again.
pub fn tell<A: 'static>(told: impl FnOnce(&mut A) -> Vec<Cmd> + Send + 'static) {
    lock(&current()).told.push(with_app(told));
}

impl Tasks {
    /// `msg`, if it's for a task: what it was waiting on, come. If not, it's the app's.
    pub(crate) fn told(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Reply { call, part } if (CALLS..CALLS * 2).contains(&call) => {
                self.replied(call, part);
                None
            }
            Msg::Woke(tag) if tag.starts_with(TURN) => {
                if let Some(id) = tag[TURN.len()..].parse().ok().filter(|id| self.work.contains_key(id)) {
                    self.ready.push(id);
                }
                None
            }
            Msg::Woke(tag) if tag.starts_with(SLEPT) => {
                let slept = tag[SLEPT.len()..].split_once(':').and_then(|(id, sleep)| Some((id.parse::<u64>().ok()?, sleep.parse::<u64>().ok()?)));
                if let Some((id, sleep)) = slept.filter(|(id, _)| self.work.contains_key(id)) {
                    self.slept.insert(sleep);
                    self.ready.push(id);
                }
                None
            }
            Msg::Stopped(call) => match self.work.iter().find(|(_, running)| running.answers == Some(call)).map(|(&id, _)| id) {
                Some(id) => {
                    self.stop(id);
                    None
                }
                None => Some(Msg::Stopped(call)),
            },
            msg => Some(msg),
        }
    }

    /// What call `call` said: kept for the task waiting on it, whose turn it is.
    fn replied(&mut self, call: u64, part: Part) {
        let waiting = self.work.iter_mut().find(|(_, running)| running.using.contains(&call));
        let done = matches!(part, Part::Done(_));
        match (self.streamed.get_mut(&call), part) {
            (Some(parts), part) => parts.push_back(match part {
                Part::Data(data) => Some(data),
                Part::Done(_) => None,
            }),
            (None, Part::Done(said)) if waiting.is_some() => drop(self.answered.insert(call, said)),
            (None, _) => return,
        }
        if let Some((&id, running)) = waiting {
            if done {
                running.using.retain(|using| *using != call);
            }
            self.ready.push(id);
        }
    }

    /// Task `id` stopped, and the calls it's waiting on.
    fn stop(&mut self, id: u64) {
        if let Some(running) = self.work.remove(&id) {
            for call in &running.using {
                self.streamed.remove(call);
            }
            self.out.extend(running.using.into_iter().map(Cmd::Stop));
        }
    }

    /// A new call's number, waited on by the running task.
    fn calling(&mut self) -> u64 {
        self.calls += 1;
        let call = CALLS + self.calls;
        if let Some(running) = self.running.and_then(|id| self.work.get_mut(&id)) {
            running.using.push(call);
        }
        call
    }
}

/// The tasks that can go on, run till none can, `app` given what they hand it and what those
/// done come to: what they all ask for.
pub(crate) fn run(shared: &Shared, app: &mut dyn Any) -> Vec<Cmd> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut out = vec![];
    loop {
        let next = {
            let mut tasks = lock(shared);
            let next = tasks.ready.pop();
            next.map(|id| (id, tasks.work.get_mut(&id).and_then(|running| running.work.take())))
        };
        let Some((id, work)) = next else { break };
        let Some(mut work) = work else { continue };
        lock(shared).running = Some(id);
        let polled = with(shared, || work.as_mut().poll(&mut cx));
        let told = {
            let mut tasks = lock(shared);
            tasks.running = None;
            match polled {
                Poll::Pending => {
                    if let Some(running) = tasks.work.get_mut(&id) {
                        running.work = Some(work);
                    }
                }
                Poll::Ready(then) => {
                    tasks.work.remove(&id);
                    tasks.told.push(then);
                }
            }
            std::mem::take(&mut tasks.told)
        };
        for told in told {
            out.extend(with(shared, || told(app)));
        }
    }
    out.extend(std::mem::take(&mut lock(shared).out));
    out
}
