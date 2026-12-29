//! Waiting a while: a sleep is woken by its own wake, so nothing else ends it early.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tau_protocol::Cmd;

use super::{SLEPT, current, lock};

/// Its turn to go on, after what's waiting for the app.
pub fn yield_now() -> impl Future<Output = ()> + Send + 'static {
    sleep(0)
}

/// `ms` milliseconds gone by: then its turn to go on.
pub fn sleep(ms: u64) -> impl Future<Output = ()> + Send + 'static {
    Sleep { ms, sleep: None }
}

struct Sleep {
    ms: u64,
    /// Its number, once it's begun.
    sleep: Option<u64>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        let shared = current();
        let mut tasks = lock(&shared);
        if let Some(sleep) = self.sleep {
            return match tasks.slept.remove(&sleep) {
                true => Poll::Ready(()),
                false => Poll::Pending,
            };
        }
        let Some(id) = tasks.running else { return Poll::Pending };
        tasks.sleeps += 1;
        let sleep = tasks.sleeps;
        tasks.out.push(Cmd::Wake { after: self.ms, tag: format!("{SLEPT}{id}:{sleep}") });
        self.sleep = Some(sleep);
        Poll::Pending
    }
}
