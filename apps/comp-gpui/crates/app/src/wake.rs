//! Wakeups for the UI loops: from another thread, and a rest while nothing can change.

use std::future::poll_fn;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use futures::future::{Either, select};
use futures::task::AtomicWaker;
use gpui_kit::AsyncApp;

/// One pending wakeup, however often `notify` ran. State published before `notify` is seen by
/// the loop after `notified` returns, so a burst collapses without losing its last update.
#[derive(Clone, Default)]
pub struct Signal(Arc<Inner>);

#[derive(Default)]
struct Inner {
    set: AtomicBool,
    waker: AtomicWaker,
}

impl Signal {
    pub fn notify(&self) {
        self.0.set.store(true, Ordering::Release);
        self.0.waker.wake();
    }

    pub async fn notified(&self) {
        poll_fn(|cx| {
            self.0.waker.register(cx.waker());
            if self.0.set.swap(false, Ordering::AcqRel) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// The next turn of a loop that runs every `period`, or only when notified while `resting`.
    pub async fn tick(&self, period: Duration, resting: bool, cx: &AsyncApp) {
        if resting {
            self.notified().await;
        } else {
            cx.background_executor().timer(period).await;
        }
    }

    pub async fn notified_within(&self, limit: Option<Duration>, cx: &AsyncApp) {
        let notified = std::pin::pin!(self.notified());
        let Some(limit) = limit else {
            return notified.await;
        };
        let timer = cx.background_executor().timer(limit);
        match select(notified, timer).await {
            Either::Left(_) | Either::Right(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use futures::FutureExt as _;
    use futures::executor::block_on;

    use super::*;

    #[test]
    fn a_burst_is_one_wakeup() {
        let signal = Signal::default();
        assert!(signal.notified().now_or_never().is_none());
        for _ in 0..1000 {
            signal.notify();
        }
        assert!(signal.notified().now_or_never().is_some());
        assert!(signal.notified().now_or_never().is_none());
    }

    #[test]
    fn a_slow_reader_still_gets_the_last_update_of_every_burst() {
        const LAST: u32 = 200_000;
        let signal = Signal::default();
        let (tx, rx) = mpsc::channel();
        let sender = signal.clone();
        let thread = std::thread::spawn(move || {
            for i in 1..=LAST {
                tx.send(i).unwrap();
                sender.notify();
            }
        });
        let mut seen = 0;
        while seen < LAST {
            block_on(signal.notified());
            if seen % 7 == 0 {
                std::thread::sleep(Duration::from_micros(200));
            }
            for i in rx.try_iter() {
                assert_eq!(i, seen + 1);
                seen = i;
            }
        }
        thread.join().unwrap();
    }
}
