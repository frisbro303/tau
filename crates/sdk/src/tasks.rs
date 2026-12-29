//! Work that waits, written as `async`: what a command it uses says (`uses(…).await`), a while
//! (`sleep(ms).await`), its turn to go on (`yield_now().await`, so what's long lets the rest
//! through), or, in a plugin built into tau, work done on a thread of its own
//! (`blocking(…).await`). An app starts it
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
    /// The tasks whose sleep is over.
    woken: std::collections::HashSet<u64>,
    /// What's come of the calls streamed, not yet taken: a part, or (none) the end.
    streamed: HashMap<u64, std::collections::VecDeque<Option<Value>>>,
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

/// Them, if there are.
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

/// `work` started: what it comes to is given `then`, with the app, as if in `update`.
pub fn spawn<A: 'static, T: Send + 'static>(work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(&mut A, T) -> Vec<Cmd> + Send + 'static) -> Task {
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

/// What `call` says: a command of tau's, typed ([`tau_protocol::calls`]).
pub fn call<C: tau_protocol::Call>(call: C) -> impl Future<Output = Result<C::Said, String>> + Send + 'static {
    let input = serde_json::to_value(&call);
    async move {
        let said = uses(C::COMMAND, input.map_err(|why| why.to_string())?).await?;
        serde_json::from_value(said).map_err(|why| format!("`{}` said what can't be read: {why}", C::COMMAND))
    }
}

/// `call`, a use of the app's command `C`, answered by `work`, given what it was given, read:
/// what it says, written.
pub fn answer_call<C: tau_protocol::Call, F>(call: u64, input: Value, work: impl FnOnce(C) -> F)
where
    F: Future<Output = Result<C::Said, String>> + Send + 'static,
{
    let work = C::read(input).map(work);
    answer(call, async move {
        let said = work?.await?;
        serde_json::to_value(said).map_err(|why| why.to_string())
    });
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

/// What a task comes to, given the app and what it asks for to add to: for [`spawn`].
pub fn then<A, T>(done: impl FnOnce(&mut A, T, &mut Vec<Cmd>) + Send + 'static) -> impl FnOnce(&mut A, T) -> Vec<Cmd> + Send + 'static {
    move |app: &mut A, said: T| {
        let mut out = vec![];
        done(app, said, &mut out);
        out
    }
}

/// What `command` says as it goes, used with `input`: each part (`Part::Data`) in turn, from
/// [`Stream::next_part`]. Dropped before it's done, it's stopped.
pub fn stream(command: &str, input: Value) -> Stream {
    Stream { call: None, command: command.to_string(), input: Some(input), done: false }
}

pub struct Stream {
    call: Option<u64>,
    command: String,
    input: Option<Value>,
    done: bool,
}

impl Stream {
    /// Its next part; none once it's done. The task waiting for it owns it: stopped, so is it.
    pub fn next_part(&mut self) -> impl Future<Output = Option<Value>> + Send + '_ {
        Next(self)
    }
}

impl Drop for Stream {
    /// Stopped, if it's still going on. Dropped with its task, as that's stopped, it's let be:
    /// the task's stopping stops it.
    fn drop(&mut self) {
        let Some(shared) = current_if() else { return };
        let Ok(mut tasks) = shared.try_lock() else { return };
        if let Some(call) = self.call.filter(|call| !self.done && tasks.streamed.contains_key(call)) {
            tasks.streamed.remove(&call);
            tasks.out.push(Cmd::Stop(call));
        }
    }
}

struct Next<'a>(&'a mut Stream);

impl Future for Next<'_> {
    type Output = Option<Value>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Value>> {
        if self.0.done {
            return Poll::Ready(None);
        }
        let shared = current();
        let mut tasks = lock(&shared);
        let call = match self.0.call {
            Some(call) => call,
            None => {
                tasks.calls += 1;
                let call = CALLS + tasks.calls;
                let command = std::mem::take(&mut self.0.command);
                let input = self.0.input.take().unwrap_or_default();
                tasks.out.push(Cmd::Use { call, command, input });
                tasks.streamed.insert(call, Default::default());
                self.0.call = Some(call);
                call
            }
        };
        if let Some(running) = tasks.running.and_then(|id| tasks.work.get_mut(&id))
            && !running.using.contains(&call)
        {
            running.using.push(call);
        }
        match tasks.streamed.get_mut(&call).and_then(|parts| parts.pop_front()) {
            Some(Some(part)) => Poll::Ready(Some(part)),
            Some(None) => {
                tasks.streamed.remove(&call);
                self.0.done = true;
                Poll::Ready(None)
            }
            None => Poll::Pending,
        }
    }
}

/// `work` done on a thread of its own, told to stop (its flag set) if its task is: then its
/// task's turn to go on, with what it came to. A panic is an error. Only in a plugin built into
/// tau, which can send from elsewhere: outside tau (in tests, with no outbox), it's done, but
/// nothing wakes its task.
#[cfg(not(target_arch = "wasm32"))]
pub fn blocking<T: Send + 'static>(
    work: impl FnOnce(&std::sync::atomic::AtomicBool) -> T + Send + 'static,
) -> impl Future<Output = Result<T, String>> + Send + 'static {
    Blocking { work: Some(Box::new(work)), came: Arc::default(), stop: Arc::default() }
}

/// `call` answered by `work`, done on a thread of its own ([`blocking`]): stopped if it's given up on.
#[cfg(not(target_arch = "wasm32"))]
pub fn answer_blocking(call: u64, work: impl FnOnce(&std::sync::atomic::AtomicBool) -> Result<Value, String> + Send + 'static) {
    answer(call, async move { blocking(work).await? });
}

/// `call`, a use of the app's command `C`, answered by `work` on a thread of its own, given
/// what it was given, read ([`answer_call`], [`blocking`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn answer_call_blocking<C>(call: u64, input: Value, work: impl FnOnce(C, &std::sync::atomic::AtomicBool) -> Result<C::Said, String> + Send + 'static)
where
    C: tau_protocol::Call + Send + 'static,
    C::Said: Send + 'static,
{
    answer_call(call, input, move |asked: C| async move { blocking(move |stop| work(asked, stop)).await? });
}

#[cfg(not(target_arch = "wasm32"))]
type Blocked<T> = Box<dyn FnOnce(&std::sync::atomic::AtomicBool) -> T + Send>;

#[cfg(not(target_arch = "wasm32"))]
struct Blocking<T> {
    work: Option<Blocked<T>>,
    came: Arc<Mutex<Option<Result<T, String>>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> Unpin for Blocking<T> {}

#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + 'static> Future for Blocking<T> {
    type Output = Result<T, String>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<T, String>> {
        let Some(work) = self.work.take() else {
            return match self.came.lock().unwrap_or_else(|e| e.into_inner()).take() {
                Some(came) => {
                    let shared = current();
                    let mut tasks = lock(&shared);
                    if let Some(id) = tasks.running {
                        tasks.woken.remove(&id);
                    }
                    Poll::Ready(came)
                }
                None => Poll::Pending,
            };
        };
        let done = |work: Blocked<T>, stop: &std::sync::atomic::AtomicBool| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(stop))).map_err(|_| "it crashed".to_string())
        };
        let (outbox, id) = (crate::outbox::current(), lock(&current()).running);
        let (came, stop) = (self.came.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let said = done(work, &stop);
            *came.lock().unwrap_or_else(|e| e.into_inner()) = Some(said);
            if let (Some(outbox), Some(id)) = (outbox, id) {
                outbox.send(vec![Cmd::Wake { after: 0, tag: format!("{TURN}{id}") }]);
            }
        });
        Poll::Pending
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> Drop for Blocking<T> {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Its turn to go on, after what's waiting for the app.
pub fn yield_now() -> impl Future<Output = ()> + Send + 'static {
    sleep(0)
}

/// `ms` milliseconds gone by: then its turn to go on.
pub fn sleep(ms: u64) -> impl Future<Output = ()> + Send + 'static {
    Sleep { ms, asleep: false }
}

struct Sleep {
    ms: u64,
    asleep: bool,
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        let shared = current();
        let mut tasks = lock(&shared);
        let Some(id) = tasks.running else { return Poll::Pending };
        if self.asleep {
            return match tasks.woken.remove(&id) {
                true => Poll::Ready(()),
                false => Poll::Pending,
            };
        }
        self.asleep = true;
        tasks.out.push(Cmd::Wake { after: self.ms, tag: format!("{TURN}{id}") });
        Poll::Pending
    }
}

impl Tasks {
    /// `msg`, if it's for a task: what it was waiting on, come. If not, it's the app's.
    pub(crate) fn told(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Reply { call, part } if call > CALLS && call < CALLS * 2 => {
                let waiting = self.work.iter_mut().find(|(_, running)| running.using.contains(&call));
                match (self.streamed.get_mut(&call), part) {
                    (Some(parts), part) => {
                        let done = matches!(part, Part::Done(_));
                        parts.push_back(match part {
                            Part::Data(data) => Some(data),
                            Part::Done(_) => None,
                        });
                        if let Some((&id, running)) = waiting {
                            if done {
                                running.using.retain(|using| *using != call);
                            }
                            self.ready.push(id);
                        }
                    }
                    (None, Part::Done(said)) => {
                        if let Some((&id, running)) = waiting {
                            running.using.retain(|using| *using != call);
                            self.answered.insert(call, said);
                            self.ready.push(id);
                        }
                    }
                    (None, Part::Data(_)) => {}
                }
                None
            }
            Msg::Woke(tag) if tag.starts_with(TURN) => {
                if let Some(id) = tag[TURN.len()..].parse().ok().filter(|id| self.work.contains_key(id)) {
                    self.woken.insert(id);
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
        self.woken.remove(&id);
        if let Some(running) = self.work.remove(&id) {
            for call in &running.using {
                self.streamed.remove(call);
            }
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
                tasks.woken.remove(&id);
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
        let said = super::uses("files.read", json!({ "path": path, "whole": true })).await?;
        said.as_str().map(str::to_string).ok_or("not text".into())
    }

    pub async fn write(path: &str, text: &str) -> Result<(), String> {
        super::uses("files.write", json!({ "path": path, "content": text })).await.map(drop)
    }

    /// `text` put at the end of `path`, made if it isn't there.
    pub async fn append(path: &str, text: &str) -> Result<(), String> {
        super::uses("files.write", json!({ "path": path, "content": text, "append": true })).await.map(drop)
    }
}
