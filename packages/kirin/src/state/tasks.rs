//! Async work that is not tied to a window.
//!
//! Kirin runs async work that is not tied to a window here (timers, and tasks that must outlive the
//! component that started them).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{OnceLock, mpsc};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use crate::state::App;
use futures_channel::oneshot;

type Wake = (Reverse<Instant>, u64, oneshot::Sender<()>);

/// Pending wake-up, ordered by its deadline and then by its sequence number.
struct Entry(Wake);
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        (self.0.0, self.0.1) == (other.0.0, other.0.1)
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.0.0, self.0.1).cmp(&(other.0.0, other.0.1))
    }
}

/// Queue to the timer thread. The first [`sleep`] starts the thread.
static TIMER: OnceLock<mpsc::Sender<(Instant, oneshot::Sender<()>)>> = OnceLock::new();

/// Resolves after `duration` on whatever thread awaits it.
///
/// Services live above every window, so they cannot use window timers. A single timer thread wakes
/// every sleeper.
pub async fn sleep(duration: Duration) {
    let sender = TIMER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<(Instant, oneshot::Sender<()>)>();
        std::thread::Builder::new()
            .name("kirin-timer".into())
            .spawn(move || {
                let mut heap = BinaryHeap::<Entry>::new();
                let mut next = 0_u64;
                loop {
                    let now = Instant::now();
                    while heap.peek().is_some_and(|e| e.0.0.0 <= now) {
                        let Entry((_, _, wake)) = heap.pop().unwrap();
                        // A dropped sleeper no longer waits, so the failed send is ignored.
                        let _ = wake.send(());
                    }
                    let received = match heap.peek() {
                        Some(e) => receiver.recv_timeout(e.0.0.0.saturating_duration_since(now)),
                        None => receiver
                            .recv()
                            .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                    };
                    match received {
                        Ok((at, wake)) => {
                            next += 1;
                            heap.push(Entry((Reverse(at), next, wake)));
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("start the timer thread");
        sender
    });
    let (wake, woken) = oneshot::channel();
    if sender.send((Instant::now() + duration, wake)).is_ok() {
        let _ = woken.await;
    }
}

/// Resolves once `condition` returns `true`.
///
/// The condition runs at once, and again whenever a signal that it reads changes. Anything that can
/// make it true must therefore be read through a tracked read.
pub async fn until(condition: impl Fn() -> bool + 'static) {
    let (met, done) = oneshot::channel();
    let mut met = Some(met);
    let _effect = zgui::reactive::RenderEffect::new(move |_| {
        if met.is_some() && condition() {
            let _ = met.take().expect("checked above").send(());
        }
    });
    let _ = done.await;
}

/// Runs `future` on the UI thread to completion, even if the component that started it unmounts.
///
/// Service bookkeeping (e.g. clearing a busy flag or publishing a result) must not be lost
/// when the form that asked for it closes. Once the shared state is gone, which happens as Kirin
/// quits, the future is dropped at its next poll.
pub fn run(future: impl Future<Output = ()> + 'static) {
    zgui::reactive::spawn_detached(WhileAlive {
        future: Box::pin(future),
    });
}

/// Future that stops unfinished once the shared state of the application is disposed.
struct WhileAlive<F> {
    future: Pin<Box<F>>,
}

impl<F: Future<Output = ()>> Future for WhileAlive<F> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if !alive() {
            return Poll::Ready(());
        }
        self.future.as_mut().poll(cx)
    }
}

/// Returns `true` while the shared state into which services publish still exists.
fn alive() -> bool {
    use zgui::prelude::*;
    App::current().is_some_and(|core| core.hub.sources.try_with_untracked(|_| ()).is_some())
}

/// Runs `future` to completion like [`run`] and lets the caller await its result.
///
/// Dropping the returned future discards the result, but the work still runs.
pub fn run_with_reply<T: 'static>(
    future: impl Future<Output = T> + 'static,
) -> impl Future<Output = Option<T>> {
    let (reply, answer) = oneshot::channel();
    run(async move {
        let _ = reply.send(future.await);
    });
    async move { answer.await.ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleepers_wake_in_deadline_order() {
        let started = Instant::now();
        let (send, receive) = mpsc::channel();
        // The deadlines are far apart so that a slow CI runner that starts or wakes a thread late
        // cannot reorder them.
        for (n, duration) in [(2, Duration::from_secs(60)), (1, Duration::from_millis(20))] {
            let send = send.clone();
            std::thread::spawn(move || {
                futures_executor_block_on(sleep(duration));
                send.send(n).unwrap();
            });
        }
        assert_eq!(receive.recv_timeout(Duration::from_secs(30)), Ok(1));
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn until_resolves_once_a_signal_makes_the_condition_true() {
        use std::task::{Context, Poll, Waker};
        use zgui::prelude::*;
        zgui::reactive::install().ok();
        let owner = Owner::new();
        owner.with(|| {
            let ready = RwSignal::new_local(false);
            let mut waiting = std::pin::pin!(until(move || ready.get()));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(waiting.as_mut().poll(&mut cx).is_pending());
            ready.set(true);
            zgui::reactive::flush();
            assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(()));
        });
    }

    // Minimal executor for the test that parks until it is woken.
    fn futures_executor_block_on<F: Future>(future: F) -> F::Output {
        use std::sync::Arc;
        use std::task::{Context, Poll, Wake, Waker};
        struct Thread(std::thread::Thread);
        impl Wake for Thread {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Thread(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
            std::thread::park();
        }
    }
}
