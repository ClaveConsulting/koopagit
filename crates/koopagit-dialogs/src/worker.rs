//! Background loading where the newest request wins: one worker thread per
//! view, requests coalesced, and results from superseded requests dropped.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};

thread_local! {
    /// `apply` closures by sink id; they only live on the UI thread.
    static SINKS: RefCell<HashMap<u64, Box<dyn Any>>> = RefCell::new(HashMap::new());
    /// `done` closures of [`background`] jobs by job id.
    static JOBS: RefCell<HashMap<u64, Box<dyn Any>>> = RefCell::new(HashMap::new());
}

/// The number of live [`LatestWorker`] result sinks on this thread, for
/// tests that check a dialog releases its workers.
#[doc(hidden)]
pub fn live_sinks() -> usize {
    SINKS.with(|s| s.borrow().len())
}

/// Runs `job` on a new thread, then `done` with its result on the UI thread.
/// Call it on the UI thread. `done` should hold weak handles: it runs even
/// when the window that started the job is gone.
pub fn background<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    static NEXT_JOB: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    let done: Box<dyn FnOnce(T)> = Box::new(done);
    JOBS.with(|j| j.borrow_mut().insert(id, Box::new(done)));
    std::thread::spawn(move || {
        let result = job();
        let _ = slint::invoke_from_event_loop(move || {
            let done = JOBS.with(|j| j.borrow_mut().remove(&id));
            if let Some(done) = done.and_then(|d| d.downcast::<Box<dyn FnOnce(T)>>().ok()) {
                done(result);
            }
        });
    });
}

/// The handle a worker uses to report results of one request.
pub struct Emit<Msg> {
    generation: u64,
    latest: Arc<AtomicU64>,
    sink: Option<u64>,
    _msg: PhantomData<fn(Msg)>,
}

impl<Msg: Send + 'static> Emit<Msg> {
    /// A newer request has been submitted since this one.
    pub fn is_stale(&self) -> bool {
        self.latest.load(Ordering::SeqCst) != self.generation
    }

    /// Delivers `msg` to the UI thread; it is dropped there if the request
    /// has become stale by then.
    pub fn send(&self, msg: Msg) {
        if self.is_stale() {
            return;
        }
        let Some(sink) = self.sink else {
            return;
        };
        let (generation, latest) = (self.generation, self.latest.clone());
        let _ = slint::invoke_from_event_loop(move || {
            if latest.load(Ordering::SeqCst) != generation {
                return;
            }
            let apply = SINKS.with(|s| {
                s.borrow()
                    .get(&sink)
                    .and_then(|b| b.downcast_ref::<Rc<dyn Fn(Msg)>>())
                    .cloned()
            });
            if let Some(apply) = apply {
                apply(msg);
            }
        });
    }
}

impl<Msg> Emit<Msg> {
    #[cfg(test)]
    fn detached(generation: u64, latest: Arc<AtomicU64>) -> Self {
        Emit {
            generation,
            latest,
            sink: None,
            _msg: PhantomData,
        }
    }
}

/// Coalescing: after receiving `first`, drain everything already queued and
/// keep the newest.
fn take_latest<T>(rx: &Receiver<(u64, T)>, first: (u64, T)) -> (u64, T) {
    let mut newest = first;
    while let Ok(next) = rx.try_recv() {
        newest = next;
    }
    newest
}

/// One background thread serving the newest request.
pub struct LatestWorker<Req> {
    tx: Sender<(u64, Req)>,
    latest: Arc<AtomicU64>,
    sink: u64,
}

impl<Req: Send + 'static> LatestWorker<Req> {
    /// `init` runs on the worker thread (e.g. `Repo::discover`), `work` runs
    /// there for each request, and `apply` runs on the UI thread for every
    /// message that is still current when it arrives.
    pub fn spawn<S, Msg: Send + 'static>(
        init: impl FnOnce() -> S + Send + 'static,
        mut work: impl FnMut(&mut S, Req, &Emit<Msg>) + Send + 'static,
        apply: impl Fn(Msg) + 'static,
    ) -> Self {
        static NEXT_SINK: AtomicU64 = AtomicU64::new(1);
        let sink = NEXT_SINK.fetch_add(1, Ordering::Relaxed);
        let apply: Rc<dyn Fn(Msg)> = Rc::new(apply);
        SINKS.with(|s| s.borrow_mut().insert(sink, Box::new(apply)));
        let latest = Arc::new(AtomicU64::new(0));
        let (tx, rx) = std::sync::mpsc::channel::<(u64, Req)>();
        let thread_latest = latest.clone();
        std::thread::spawn(move || {
            let mut state = init();
            while let Ok(first) = rx.recv() {
                let (generation, req) = take_latest(&rx, first);
                let emit = Emit {
                    generation,
                    latest: thread_latest.clone(),
                    sink: Some(sink),
                    _msg: PhantomData,
                };
                if emit.is_stale() {
                    continue;
                }
                work(&mut state, req, &emit);
            }
        });
        LatestWorker { tx, latest, sink }
    }

    /// Queues `req`; every older queued or running request becomes stale.
    pub fn submit(&self, req: Req) {
        let generation = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send((generation, req));
    }

    /// Makes every queued or running request stale without starting another.
    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
    }
}

impl<Req> Drop for LatestWorker<Req> {
    fn drop(&mut self) {
        // Results still in flight find no sink; the thread exits once the
        // sender is gone.
        self.latest.fetch_add(1, Ordering::SeqCst);
        let sink = self.sink;
        let _ = SINKS.try_with(|s| s.borrow_mut().remove(&sink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn take_latest_keeps_newest_queued() {
        let (tx, rx) = std::sync::mpsc::channel();
        for g in 2..=5 {
            tx.send((g, g * 10)).unwrap();
        }
        assert_eq!(take_latest(&rx, (1, 10)), (5, 50));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn stale_emits_are_flagged() {
        let latest = Arc::new(AtomicU64::new(3));
        let e: Emit<()> = Emit::detached(2, latest.clone());
        assert!(e.is_stale());
        latest.store(2, Ordering::SeqCst);
        assert!(!e.is_stale());
    }
}
