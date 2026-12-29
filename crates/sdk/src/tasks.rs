//! Work that waits, written as `async`: what a command it uses says (`uses(…).await`), or its
//! turn to go on (`yield_now().await`, so what's long lets the rest through). An app starts it
//! in `init` or `update`: as an answer to one of its commands (`answer`), or with what's to be
//! done with what it comes to (`spawn`, its `then` run as if in `update`, with the app). A task's
//! handle dropped, it's stopped, and what it was using with it.
//!
//! It's run by the app's [`Runtime`](crate::Runtime) and the messages it's told, on no thread of
//! its own (wasm has none): a `Use` is answered by a `Reply`, a turn's a `Wake` that comes behind
//! what's already waiting. Neither is the app told.

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};

use serde_json::Value;
use tau_protocol::{Cmd, Msg, Part};

/// What's done with the app once a task's done.
type Then = Box<dyn FnOnce(&mut dyn Any) -> Vec<Cmd> + Send>;
type Work = Pin<Box<dyn Future<Output = Then> + Send>>;

/// The calls tasks make are numbered from here: an app's own are below, the runtime's agents' above.
const CALLS: u64 = 1 << 61;
/// The tag of a task's turn to go on.
const TURN: &str = "tau-sdk:turn:";

/// The tasks of one app.
#[derive(Default)]
pub(crate) struct Tasks {
    next: u64,
    calls: u64,
    work: HashMap<u64, Running>,
    /// Those that can go on, in turn.
    ready: Vec<u64>,
    /// What tasks ask for, to be sent.
    out: Vec<Cmd>,
    /// The task being run, and what's come of the calls tasks are waiting on.
    running: Option<u64>,
    answered: HashMap<u64, Result<Value, String>>,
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
    static CURRENT: std::cell::RefCell<Option<Shared>> = const { std::cell::RefCell::new(None) };
}

fn lock(tasks: &Shared) -> std::sync::MutexGuard<'_, Tasks> {
    tasks.lock().unwrap_or_else(|e| e.into_inner())
}

/// The tasks of the app being told something on this thread.
fn current() -> Shared {
    CURRENT.with(|current| current.borrow().clone()).expect("tasks are started from an app's init or update, as tau runs it")
}

/// `told`, with `tasks` the current ones.
pub(crate) fn with<R>(tasks: &Shared, told: impl FnOnce() -> R) -> R {
    let had = CURRENT.with(|current| current.replace(Some(tasks.clone())));
    let said = told();
    CURRENT.with(|current| current.replace(had));
    said
}

/// A task: dropped, it's stopped.
pub struct Task {
    id: u64,
    tasks: Weak<Mutex<Tasks>>,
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

/// `work` started: what it comes to is given `then`, with the app, as if in `update`.
pub fn spawn<A: 'static, T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
    then: impl FnOnce(&mut A, T) -> Vec<Cmd> + Send + 'static,
) -> Task {
    let work = async move {
        let done = work.await;
        Box::new(move |app: &mut dyn Any| match app.downcast_mut::<A>() {
            Some(app) => then(app, done),
            None => vec![],
        }) as Then
    };
    start(Box::pin(work), None)
}

/// `call`, a use of one of the app's commands, answered with what `work` comes to: stopped if
/// the call's given up on.
pub fn answer(call: u64, work: impl Future<Output = Result<Value, String>> + Send + 'static) {
    let work = async move {
        let said = work.await;
        Box::new(move |_: &mut dyn Any| vec![crate::done(call, said)]) as Then
    };
    std::mem::forget(start(Box::pin(work), Some(call)));
}

/// What the call the running task answers says before it's done.
pub fn data(value: Value) {
    let shared = current();
    let mut tasks = lock(&shared);
    if let Some(call) = tasks.running.and_then(|id| tasks.work.get(&id)).and_then(|running| running.answers) {
        tasks.out.push(Cmd::Reply { call, part: Part::Data(value) });
    }
}

/// What `command` says, used with `input`.
pub fn uses(command: &str, input: Value) -> impl Future<Output = Result<Value, String>> + Send + 'static {
    Using { call: None, command: command.to_string(), input: Some(input) }
}

struct Using {
    call: Option<u64>,
    command: String,
    input: Option<Value>,
}

impl Future for Using {
    type Output = Result<Value, String>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        let shared = current();
        let mut tasks = lock(&shared);
        match self.call {
            None => {
                tasks.calls += 1;
                let call = CALLS + tasks.calls;
                let command = std::mem::take(&mut self.command);
                let input = self.input.take().unwrap_or_default();
                tasks.out.push(Cmd::Use { call, command, input });
                if let Some(running) = tasks.running.and_then(|id| tasks.work.get_mut(&id)) {
                    running.using.push(call);
                }
                self.call = Some(call);
                Poll::Pending
            }
            Some(call) => match tasks.answered.remove(&call) {
                Some(said) => Poll::Ready(said),
                None => Poll::Pending,
            },
        }
    }
}

/// Its turn to go on, after what's waiting for the app.
pub fn yield_now() -> impl Future<Output = ()> + Send + 'static {
    Yield(false)
}

struct Yield(bool);

impl Future for Yield {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        let shared = current();
        let mut tasks = lock(&shared);
        if let Some(id) = tasks.running {
            tasks.out.push(Cmd::Wake { after: 0, tag: format!("{TURN}{id}") });
        }
        Poll::Pending
    }
}

impl Tasks {
    /// `msg`, if it's for a task: what it was waiting on, come. If not, it's the app's.
    pub(crate) fn told(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Reply { call, part } if call > CALLS && call < CALLS * 2 => {
                if let Part::Done(said) = part
                    && let Some((&id, running)) = self.work.iter_mut().find(|(_, running)| running.using.contains(&call))
                {
                    running.using.retain(|using| *using != call);
                    self.answered.insert(call, said);
                    self.ready.push(id);
                }
                None
            }
            Msg::Woke(tag) if tag.starts_with(TURN) => {
                if let Some(id) = tag[TURN.len()..].parse().ok().filter(|id| self.work.contains_key(id)) {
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

    /// Task `id` stopped, and the calls it's waiting on.
    fn stop(&mut self, id: u64) {
        if let Some(running) = self.work.remove(&id) {
            self.out.extend(running.using.into_iter().map(Cmd::Stop));
        }
    }
}

/// The tasks that can go on, run till none can, `app` given what those done come to: what
/// they all ask for.
pub(crate) fn run(shared: &Shared, app: &mut dyn Any) -> Vec<Cmd> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut out = vec![];
    loop {
        let next = {
            let mut tasks = lock(shared);
            let next = tasks.ready.pop();
            next.and_then(|id| Some((id, tasks.work.get_mut(&id)?.work.take()?)))
        };
        let Some((id, mut work)) = next else {
            match lock(shared).ready.is_empty() {
                true => break,
                false => continue,
            }
        };
        lock(shared).running = Some(id);
        let polled = with(shared, || work.as_mut().poll(&mut cx));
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
                drop(tasks);
                out.extend(with(shared, || then(app)));
            }
        }
    }
    out.extend(std::mem::take(&mut lock(shared).out));
    out
}

/// Files, through tau's `files` plugin, waited for.
pub mod files {
    use serde_json::json;

    /// The text at `path`, whole.
    pub async fn read(path: &str) -> Result<String, String> {
        crate::files::text(super::uses("files.read", json!({ "path": path, "whole": true })).await)
    }

    pub async fn write(path: &str, text: &str) -> Result<(), String> {
        super::uses("files.write", json!({ "path": path, "content": text })).await.map(drop)
    }

    /// `text` put at the end of `path`, made if it isn't there.
    pub async fn append(path: &str, text: &str) -> Result<(), String> {
        super::uses("files.write", json!({ "path": path, "content": text, "append": true })).await.map(drop)
    }
}
