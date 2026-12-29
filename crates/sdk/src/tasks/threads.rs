//! Threads, in a plugin built into tau: work done on one, waited for ([`blocking`]), and what
//! they send, heard as it comes ([`channel`], [`each`]). A thread wakes the task waiting for it
//! through the plugin's outbox, so a task's turn still comes with what the app's told.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};

use serde_json::Value;
use tau_protocol::{Call, Cmd, Error};

use super::{TURN, Task, answer, answer_call, running, spawn, tell};
use crate::outbox::{self, Outbox};

/// Task `id`'s turn, from elsewhere.
fn wake(outbox: &Outbox, id: u64) {
    outbox.send(vec![Cmd::Wake { after: 0, tag: format!("{TURN}{id}") }]);
}

/// `work` done on a thread of its own, told to stop (its flag set) if its task is: then its
/// task's turn to go on, with what it came to. A panic is an error. Outside tau (in tests, with
/// no outbox), it's done, but nothing wakes its task.
pub fn blocking<T: Send + 'static>(work: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> impl Future<Output = Result<T, Error>> + Send + 'static {
    Blocking { work: Some(Box::new(work)), came: Arc::default(), stop: Arc::default() }
}

/// `call` answered by `work`, done on a thread of its own: stopped if it's given up on.
pub fn answer_blocking(call: u64, work: impl FnOnce(&AtomicBool) -> Result<Value, Error> + Send + 'static) {
    answer(call, async move { blocking(work).await? });
}

/// `call`, a use of the app's command `C`, answered by `work` on a thread of its own, given
/// what it was given, read.
pub fn answer_call_blocking<C>(call: u64, input: Value, work: impl FnOnce(C, &AtomicBool) -> Result<C::Said, Error> + Send + 'static)
where
    C: Call + Send + 'static,
    C::Said: Send + 'static,
{
    answer_call(call, input, move |asked: C| async move { blocking(move |stop| work(asked, stop)).await? });
}

type Blocked<T> = Box<dyn FnOnce(&AtomicBool) -> T + Send>;

struct Blocking<T> {
    work: Option<Blocked<T>>,
    came: Arc<Mutex<Option<Result<T, Error>>>>,
    stop: Arc<AtomicBool>,
}

impl<T> Unpin for Blocking<T> {}

impl<T: Send + 'static> Future for Blocking<T> {
    type Output = Result<T, Error>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<T, Error>> {
        let Some(work) = self.work.take() else {
            return self.came.lock().unwrap_or_else(|e| e.into_inner()).take().map_or(Poll::Pending, Poll::Ready);
        };
        let (outbox, id) = (outbox::current(), running().map(|(_, id)| id));
        let (came, stop) = (self.came.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&stop))).map_err(|_| Error::from("it crashed"));
            *came.lock().unwrap_or_else(|e| e.into_inner()) = Some(said);
            if let (Some(outbox), Some(id)) = (outbox, id) {
                wake(&outbox, id);
            }
        });
        Poll::Pending
    }
}

impl<T> Drop for Blocking<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A way for threads to send a task what they have: each item, in turn, heard by the task
/// waiting on the [`Receiver`]. Made in `init` or `update`, where the plugin's outbox is.
pub fn channel<T: Send + 'static>() -> (Sender<T>, Receiver<T>) {
    let shared = Arc::new(Mutex::new(Channel { items: VecDeque::new(), waiting: None, senders: 1, heard: true, outbox: outbox::current() }));
    (Sender(shared.clone()), Receiver(shared))
}

struct Channel<T> {
    items: VecDeque<T>,
    /// The task waiting for the next, if one is.
    waiting: Option<u64>,
    senders: usize,
    /// It's still heard: its receiver's there.
    heard: bool,
    outbox: Option<Outbox>,
}

fn open<T>(channel: &Mutex<Channel<T>>) -> MutexGuard<'_, Channel<T>> {
    channel.lock().unwrap_or_else(|e| e.into_inner())
}

impl<T> Channel<T> {
    /// The task waiting, if one is, woken.
    fn wake(&mut self) {
        if let (Some(id), Some(outbox)) = (self.waiting.take(), &self.outbox) {
            wake(outbox, id);
        }
    }
}

pub struct Sender<T>(Arc<Mutex<Channel<T>>>);

impl<T> Sender<T> {
    /// `item` sent: whether it's still heard.
    pub fn send(&self, item: T) -> bool {
        let mut channel = open(&self.0);
        if channel.heard {
            channel.items.push_back(item);
            channel.wake();
        }
        channel.heard
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        open(&self.0).senders += 1;
        Sender(self.0.clone())
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut channel = open(&self.0);
        channel.senders -= 1;
        if channel.senders == 0 {
            channel.wake();
        }
    }
}

pub struct Receiver<T>(Arc<Mutex<Channel<T>>>);

impl<T> Receiver<T> {
    /// The next item sent; none once there are no senders left.
    pub fn recv(&mut self) -> impl Future<Output = Option<T>> + Send + '_
    where
        T: Send,
    {
        Recv(self)
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut channel = open(&self.0);
        channel.heard = false;
        channel.items.clear();
    }
}

struct Recv<'a, T>(&'a mut Receiver<T>);

impl<T> Future for Recv<'_, T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<T>> {
        let mut channel = open(&self.0.0);
        if let Some(item) = channel.items.pop_front() {
            return Poll::Ready(Some(item));
        }
        if channel.senders == 0 {
            return Poll::Ready(None);
        }
        channel.waiting = running().map(|(_, id)| id);
        Poll::Pending
    }
}

/// Each item sent on `items`, handed the app with `told`, as it comes, till there are no senders.
pub fn each<A: 'static, T: Send + 'static>(mut items: Receiver<T>, told: fn(&mut A, T) -> Vec<Cmd>) -> Task {
    let heard = async move {
        while let Some(item) = items.recv().await {
            tell(move |app: &mut A| told(app, item));
        }
    };
    spawn(heard, |_: &mut A, ()| vec![])
}
