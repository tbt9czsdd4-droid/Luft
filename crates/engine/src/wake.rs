//! Coalesced wakeups telling the event consumer (the UI thread) that engine output is waiting.
//!
//! Worker threads push events through an [`EventSender`], which pokes an [`EngineWaker`] after
//! each one. The waker calls its callback at most once until the consumer answers with
//! [`EngineWaker::begin_drain`], so a flood of output never floods the consumer's event loop.
//! The callback is UI-agnostic: it typically just posts a task to the owner's event loop.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How soon the consumer needs to see an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakePriority {
    /// Can wait while the consumer has muted the waker (search info, raw I/O log lines).
    Routine,
    /// Always wakes the consumer, which has to react (`bestmove`, readiness, failures).
    Urgent,
}

#[derive(Debug, Default)]
struct WakeState {
    /// The callback was called and the consumer has not started draining yet.
    pending: bool,
    /// Routine wakes are held back.
    muted: bool,
    /// A routine wake was held back since the last [`EngineWaker::begin_drain`].
    missed: bool,
}

struct Inner {
    state: Mutex<WakeState>,
    callback: Box<dyn Fn() + Send + Sync>,
}

/// Coalescing, mutable wakeup handle shared by engine workers and the event consumer.
///
/// No event is ever stranded: whatever arrives before `begin_drain` is seen by that drain, and
/// whatever arrives later calls the callback again (after [`Self::unmute`] at the latest).
#[derive(Clone)]
pub struct EngineWaker {
    inner: Arc<Inner>,
}

impl EngineWaker {
    /// `callback` runs on worker threads (or in [`Self::unmute`]) and must not block.
    pub fn new(callback: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::default(),
                callback: Box::new(callback),
            }),
        }
    }

    /// Asks the consumer to drain, unless it was already asked or `priority` is held back.
    pub fn wake(&self, priority: WakePriority) {
        let mut state = self.lock();
        if state.pending {
            return;
        }
        if state.muted && priority == WakePriority::Routine {
            state.missed = true;
            return;
        }
        state.pending = true;
        drop(state);
        (self.inner.callback)();
    }

    /// Re-arms the waker. Call this *before* emptying the event channel.
    pub fn begin_drain(&self) {
        let mut state = self.lock();
        state.pending = false;
        state.missed = false;
    }

    /// Holds back routine wakes until [`Self::unmute`].
    pub fn mute(&self) {
        self.lock().muted = true;
    }

    /// Lets routine wakes through again, waking at once if one was held back.
    pub fn unmute(&self) {
        let mut state = self.lock();
        state.muted = false;
        let missed = std::mem::take(&mut state.missed);
        drop(state);
        if missed {
            self.wake(WakePriority::Routine);
        }
    }

    fn lock(&self) -> MutexGuard<'_, WakeState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Events that know how soon their consumer needs them.
pub(crate) trait WakeEvent {
    fn wake_priority(&self) -> WakePriority;
}

/// Wakes the consumer when dropped, so it notices a closed channel (e.g. a panicked worker).
struct WakeOnDrop(Option<EngineWaker>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        if let Some(waker) = &self.0 {
            waker.wake(WakePriority::Urgent);
        }
    }
}

/// Channel sender that wakes the consumer after every event (if it has a waker).
pub(crate) struct EventSender<T> {
    // Fields drop in declaration order: the channel closes before the final wake.
    tx: Sender<T>,
    waker: WakeOnDrop,
}

impl<T: WakeEvent> EventSender<T> {
    pub(crate) fn new(tx: Sender<T>, waker: Option<EngineWaker>) -> Self {
        Self {
            tx,
            waker: WakeOnDrop(waker),
        }
    }

    /// Sends `event`; a consumer that is gone is ignored.
    pub(crate) fn send(&self, event: T) {
        let priority = event.wake_priority();
        if self.tx.send(event).is_ok()
            && let Some(waker) = &self.waker.0
        {
            waker.wake(priority);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, TryRecvError};

    use super::*;

    impl WakeEvent for u32 {
        fn wake_priority(&self) -> WakePriority {
            WakePriority::Routine
        }
    }

    fn counting_waker() -> (EngineWaker, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let waker = EngineWaker::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        (waker, count)
    }

    #[test]
    fn wakes_are_coalesced_until_the_next_drain() {
        let (waker, count) = counting_waker();
        for _ in 0..100 {
            waker.wake(WakePriority::Routine);
            waker.wake(WakePriority::Urgent);
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);

        waker.begin_drain();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        waker.wake(WakePriority::Routine);
        waker.wake(WakePriority::Routine);
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn muting_holds_back_routine_wakes_only() {
        let (waker, count) = counting_waker();
        waker.mute();
        waker.wake(WakePriority::Routine);
        assert_eq!(count.load(Ordering::SeqCst), 0);
        waker.wake(WakePriority::Urgent);
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // The urgent drain already covered the held-back event: unmuting stays silent.
        waker.begin_drain();
        waker.unmute();
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // An event held back since the last drain is delivered on unmute, once.
        waker.mute();
        waker.wake(WakePriority::Routine);
        waker.wake(WakePriority::Routine);
        waker.unmute();
        waker.unmute();
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn dropping_the_sender_closes_the_channel_before_waking() {
        let (tx, rx) = mpsc::channel::<u32>();
        let rx = Mutex::new(rx);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_by_callback = Arc::clone(&seen);
        let waker = EngineWaker::new(move || {
            let received = rx.lock().expect("receiver").try_recv();
            seen_by_callback.lock().expect("seen").push(received);
        });
        let sender = EventSender::new(tx, Some(waker.clone()));
        sender.send(7);
        waker.begin_drain();
        // Even a muted consumer must learn that the worker is gone.
        waker.mute();
        drop(sender);
        assert_eq!(
            *seen.lock().expect("seen"),
            vec![Ok(7), Err(TryRecvError::Disconnected)]
        );
    }

    #[test]
    fn no_event_is_stranded_by_concurrent_drains_and_mutes() {
        const EVENTS: u32 = 20_000;
        let (wake_tx, wake_rx) = mpsc::channel();
        let waker = EngineWaker::new(move || {
            let _ = wake_tx.send(());
        });
        let (tx, rx) = mpsc::channel::<u32>();
        let sender = EventSender::new(tx, Some(waker.clone()));
        let producer = std::thread::spawn(move || {
            for i in 0..EVENTS {
                sender.send(i);
            }
            // Keep the sender alive: its drop would wake the consumer once more.
            sender
        });

        let mut received = 0;
        let mut drains = 0_u32;
        while received < EVENTS {
            // Times out only if an event was stranded without a wakeup.
            wake_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("wakeup for waiting events");
            waker.begin_drain();
            waker.mute();
            received += u32::try_from(rx.try_iter().count()).expect("count");
            waker.unmute();
            drains += 1;
        }
        assert_eq!(received, EVENTS);
        assert!(drains <= EVENTS);
        drop(producer.join().expect("producer"));
    }
}
