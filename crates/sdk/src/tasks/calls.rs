//! Commands used from a task: what one says last ([`uses`], typed: [`call`]), or each part as
//! it comes ([`stream`]); and an app's own command answered, typed ([`answer_call`]).

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

use serde_json::Value;
use tau_protocol::calls::Streams;
use tau_protocol::{Call, Cmd, Error, ErrorKind};

use super::{answer, current, current_if, lock};

/// What `command` says, used with `input`.
pub fn uses(command: &str, input: Value) -> impl Future<Output = Result<Value, Error>> + Send + 'static {
    Using { call: None, within: None, command: command.to_string(), input: Some(input) }
}

/// What `command` says, used with `input` as the caller of the call `within`, which the app's
/// answering: as an agent's tools are used.
pub fn uses_within(within: u64, command: &str, input: Value) -> impl Future<Output = Result<Value, Error>> + Send + 'static {
    Using { call: None, within: Some(within), command: command.to_string(), input: Some(input) }
}

struct Using {
    call: Option<u64>,
    within: Option<u64>,
    command: String,
    input: Option<Value>,
}

impl Future for Using {
    type Output = Result<Value, Error>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        let shared = current();
        let mut tasks = lock(&shared);
        if let Some(call) = self.call {
            return tasks.answered.remove(&call).map_or(Poll::Pending, Poll::Ready);
        }
        let call = tasks.calling();
        let (command, input) = (std::mem::take(&mut self.command), self.input.take().unwrap_or_default());
        tasks.out.push(match self.within {
            Some(within) => Cmd::UseWithin { within, call, command, input },
            None => Cmd::Use { call, command, input },
        });
        self.call = Some(call);
        Poll::Pending
    }
}

/// What `call` says: a command of tau's, typed ([`tau_protocol::calls`]).
pub fn call<C: Call>(call: C) -> impl Future<Output = Result<C::Said, Error>> + Send + 'static {
    let input = serde_json::to_value(&call);
    async move {
        let input = input.map_err(|why| Error::new(ErrorKind::Invalid, why.to_string()))?;
        let said = uses(C::COMMAND, input).await?;
        serde_json::from_value(said).map_err(|why| Error::new(ErrorKind::Invalid, format!("`{}` said what can't be read: {why}", C::COMMAND)))
    }
}

/// `call`, a use of the app's command `C`, answered by `work`, given what it was given, read:
/// what it says, written.
pub fn answer_call<C: Call, F>(call: u64, input: Value, work: impl FnOnce(C) -> F)
where
    F: Future<Output = Result<C::Said, Error>> + Send + 'static,
{
    let work = C::read(input).map(work);
    answer(call, async move {
        let said = work?.await?;
        serde_json::to_value(said).map_err(|why| Error::new(ErrorKind::Invalid, why.to_string()))
    });
}

/// What `asked` says as it goes: each part (`Part::Data`) in turn, from [`Stream::next_part`].
/// Dropped before it's done, it's stopped.
pub fn stream<C: Streams>(asked: C) -> Stream<C> {
    let input = serde_json::to_value(&asked).unwrap_or_default();
    Stream { call: None, input: Some(input), done: false, parts: PhantomData }
}

pub struct Stream<C> {
    call: Option<u64>,
    input: Option<Value>,
    done: bool,
    parts: PhantomData<fn() -> C>,
}

impl<C: Streams> Stream<C> {
    /// Its next part, read; none once it's done. The task waiting for it owns it: stopped, so
    /// is it.
    pub fn next_part(&mut self) -> impl Future<Output = Option<Result<C::Part, Error>>> + Send + '_ {
        let read = |part: Value| {
            serde_json::from_value(part).map_err(|why| Error::new(ErrorKind::Invalid, format!("`{}` said what can't be read: {why}", C::COMMAND)))
        };
        async move { Next(self).await.map(read) }
    }
}

impl<C> Drop for Stream<C> {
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

struct Next<'a, C: Streams>(&'a mut Stream<C>);

impl<C: Streams> Future for Next<'_, C> {
    type Output = Option<Value>;

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Value>> {
        if self.0.done {
            return Poll::Ready(None);
        }
        let shared = current();
        let mut tasks = lock(&shared);
        let call = match self.0.call {
            Some(call) => {
                if let Some(running) = tasks.running.and_then(|id| tasks.work.get_mut(&id))
                    && !running.using.contains(&call)
                {
                    running.using.push(call);
                }
                call
            }
            None => {
                let call = tasks.calling();
                let input = self.0.input.take().unwrap_or_default();
                tasks.out.push(Cmd::Use { call, command: C::COMMAND.into(), input });
                tasks.streamed.insert(call, Default::default());
                self.0.call = Some(call);
                call
            }
        };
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
