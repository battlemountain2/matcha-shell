//! Debounced, coalescing, latest-wins async slider writer.
//!
//! Hardware sliders (especially DDC/CI `ddcutil setvcp 10`) can take
//! 300ms-1200ms per write. Writing synchronously per drag event freezes
//! the UI and builds up a stale queue. [`SliderCoalescer`] enforces:
//! - at most one in-flight write (zero queue pileup),
//! - rapid drag events coalesce so only the latest value is sent,
//! - release/commit bypasses debounce so the final value is always applied,
//! - errors roll back honestly to the last confirmed value (stale errors
//!   from superseded drag values are ignored).
//!
//! [`AsyncSliderHandle`] runs the coalescer on a dedicated background
//! thread with a `Condvar` (zero polling, off the UI and daemon hot path).

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum SliderEvent {
    /// Hardware confirmed `value`. `latest` is true when no newer drag
    /// value is queued behind it.
    Applied { value: f32, latest: bool },
    /// Hardware write failed and no newer value superseded it; UI should
    /// roll back honestly to `rollback`.
    Failed { rollback: f32, error: String },
}

#[derive(Clone, Copy, Debug)]
struct PendingWrite {
    value: f32,
    committed: bool,
    due_at: Instant,
}

/// Pure, deterministic coalescing state machine (no threads, injectable time).
#[derive(Debug)]
pub struct SliderCoalescer {
    debounce: Duration,
    max_wait: Duration,
    last_confirmed: f32,
    pending: Option<PendingWrite>,
    burst_start: Option<Instant>,
    in_flight: Option<f32>,
    eps: f32,
}

impl SliderCoalescer {
    pub fn new(debounce: Duration, initial: f32) -> Self {
        let max_wait = debounce.saturating_mul(3);
        Self {
            debounce,
            max_wait,
            last_confirmed: initial.clamp(0.0, 1.0),
            pending: None,
            burst_start: None,
            in_flight: None,
            eps: 0.004, // < 0.5% step
        }
    }

    pub fn last_confirmed(&self) -> f32 {
        self.last_confirmed
    }

    pub fn is_busy(&self) -> bool {
        self.in_flight.is_some() || self.pending.is_some()
    }

    /// Update the known-good baseline from an external snapshot when no
    /// local drag or write is active.
    pub fn sync_confirmed(&mut self, value: f32) {
        if !self.is_busy() {
            self.last_confirmed = value.clamp(0.0, 1.0);
        }
    }

    /// Queue a drag update. Latest value always wins; capped at `max_wait`
    /// from burst start so continuous dragging still sends periodic updates.
    pub fn submit(&mut self, value: f32, now: Instant) {
        let v = value.clamp(0.0, 1.0);
        let start = *self.burst_start.get_or_insert(now);
        let max_dl = start + self.max_wait;
        let due_at = (now + self.debounce).min(max_dl);
        self.pending = Some(PendingWrite {
            value: v,
            committed: false,
            due_at,
        });
    }

    /// Queue the final value on pointer release or discrete step. Bypasses
    /// debounce so the final value is guaranteed to be dispatched promptly.
    pub fn commit(&mut self, value: f32, now: Instant) {
        let v = value.clamp(0.0, 1.0);
        // If this exact value is already in flight and nothing newer sits
        // pending, avoid issuing a duplicate redundant write.
        if let Some(cur) = self.in_flight {
            if (cur - v).abs() <= self.eps && self.pending.is_none() {
                return;
            }
        }
        self.burst_start = None;
        self.pending = Some(PendingWrite {
            value: v,
            committed: true,
            due_at: now,
        });
    }

    /// Earliest instant the worker should wake up if idle with a pending write.
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.in_flight.is_some() {
            return None;
        }
        self.pending.map(|p| p.due_at)
    }

    /// Pop the next write to execute if none is in flight and it is due.
    pub fn next_dispatch(&mut self, now: Instant) -> Option<f32> {
        if self.in_flight.is_some() {
            return None;
        }
        let p = self.pending?;
        if !p.committed && now < p.due_at {
            return None;
        }
        self.pending = None;
        self.burst_start = None;
        // Skip redundant no-op writes back to the already-confirmed value
        // unless nothing was ever committed and caller explicitly wants it.
        if !p.committed && (p.value - self.last_confirmed).abs() <= self.eps {
            return None;
        }
        self.in_flight = Some(p.value);
        Some(p.value)
    }

    /// Record completion of an in-flight write.
    pub fn complete(
        &mut self,
        written: f32,
        result: Result<(), String>,
        now: Instant,
    ) -> Option<SliderEvent> {
        self.in_flight = None;
        match result {
            Ok(()) => {
                self.last_confirmed = written.clamp(0.0, 1.0);
                let has_newer = if let Some(p) = &mut self.pending {
                    if (p.value - written).abs() <= self.eps {
                        self.pending = None;
                        self.burst_start = None;
                        false
                    } else {
                        // A newer target waited behind a slow write: run it immediately.
                        p.due_at = now;
                        true
                    }
                } else {
                    false
                };
                Some(SliderEvent::Applied {
                    value: self.last_confirmed,
                    latest: !has_newer,
                })
            }
            Err(error) => {
                if self.pending.is_some() {
                    // Superseded by a newer user target; don't jitter back.
                    None
                } else {
                    Some(SliderEvent::Failed {
                        rollback: self.last_confirmed,
                        error,
                    })
                }
            }
        }
    }
}

struct SharedState {
    coalescer: SliderCoalescer,
    stop: bool,
}

/// Dedicated background worker running a [`SliderCoalescer`] off the UI thread.
pub struct AsyncSliderHandle {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    events: Receiver<SliderEvent>,
    worker: Option<JoinHandle<()>>,
}

impl AsyncSliderHandle {
    pub fn spawn<F>(name: &str, debounce: Duration, initial: f32, mut runner: F) -> Self
    where
        F: FnMut(f32) -> Result<(), String> + Send + 'static,
    {
        let shared = Arc::new((
            Mutex::new(SharedState {
                coalescer: SliderCoalescer::new(debounce, initial),
                stop: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx): (Sender<SliderEvent>, Receiver<SliderEvent>) = channel();
        let bg = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let (lock, cv) = &*bg;
                loop {
                    let target = {
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        loop {
                            if guard.stop {
                                return;
                            }
                            let now = Instant::now();
                            if let Some(val) = guard.coalescer.next_dispatch(now) {
                                break val;
                            }
                            match guard.coalescer.next_deadline() {
                                Some(dl) => {
                                    let wait = dl.saturating_duration_since(now);
                                    if wait.is_zero() {
                                        continue;
                                    }
                                    guard = match cv.wait_timeout(guard, wait) {
                                        Ok((g, _)) => g,
                                        Err(_) => return,
                                    };
                                }
                                None => {
                                    guard = match cv.wait(guard) {
                                        Ok(g) => g,
                                        Err(_) => return,
                                    };
                                }
                            }
                        }
                    };
                    // Run hardware/IPC write completely outside any lock.
                    let res = runner(target);
                    let ev = {
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        guard.coalescer.complete(target, res, Instant::now())
                    };
                    if let Some(event) = ev {
                        let _ = tx.send(event);
                    }
                }
            })
            .expect("spawn slider worker");
        Self {
            shared,
            events: rx,
            worker: Some(worker),
        }
    }

    pub fn submit(&self, value: f32) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.coalescer.submit(value, Instant::now());
            cv.notify_one();
        }
    }

    pub fn commit(&self, value: f32) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.coalescer.commit(value, Instant::now());
            cv.notify_one();
        }
    }

    pub fn sync_confirmed(&self, value: f32) {
        let (lock, _cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.coalescer.sync_confirmed(value);
        }
    }

    pub fn poll_events(&self) -> Vec<SliderEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.try_recv() {
            out.push(ev);
        }
        out
    }
}

impl Drop for AsyncSliderHandle {
    fn drop(&mut self) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.stop = true;
            cv.notify_all();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn rapid_drag_coalesces_to_latest_wins() {
        let t0 = Instant::now();
        let mut c = SliderCoalescer::new(Duration::from_millis(50), 0.2);
        for i in 1..=20 {
            let t = t0 + Duration::from_millis(i * 2);
            c.submit(i as f32 / 20.0, t);
        }
        // Still inside debounce window after last drag event (t=40ms, due=90ms).
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(60)), None);
        // Once debounce expires, only the latest value (1.0) is dispatched.
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(95)), Some(1.0));
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(200)), None);
    }

    #[test]
    fn continuous_drag_flushes_at_max_wait() {
        let t0 = Instant::now();
        let mut c = SliderCoalescer::new(Duration::from_millis(40), 0.1);
        // Drag continuously every 20ms; max_wait = 120ms.
        for i in 0..8 {
            c.submit(0.2 + i as f32 * 0.08, t0 + Duration::from_millis(i * 20));
        }
        // At t=140ms (> max_wait 120ms), must dispatch even though debounce kept resetting.
        let got = c.next_dispatch(t0 + Duration::from_millis(140));
        assert!(got.is_some(), "expected periodic flush at max_wait");
        assert!((got.unwrap() - 0.76).abs() < 0.01);
    }

    #[test]
    fn in_flight_never_piles_up_intermediates_and_release_always_applies() {
        let t0 = Instant::now();
        let mut c = SliderCoalescer::new(Duration::from_millis(50), 0.3);
        let mut written = Vec::new();

        c.submit(0.4, t0);
        let first = c.next_dispatch(t0 + Duration::from_millis(60)).unwrap();
        written.push(first);
        // While 0.4 is in flight, user drags wildly then releases at 0.85.
        for v in [0.5, 0.6, 0.7, 0.9, 0.8] {
            c.submit(v, t0 + Duration::from_millis(65));
            assert_eq!(c.next_dispatch(t0 + Duration::from_millis(200)), None);
        }
        c.commit(0.85, t0 + Duration::from_millis(70));
        // Still blocked until first in-flight finishes.
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(75)), None);

        let ev = c.complete(first, Ok(()), t0 + Duration::from_millis(80));
        assert_eq!(ev, Some(SliderEvent::Applied { value: 0.4, latest: false }));

        // Only final committed 0.85 is dispatched next — zero intermediates!
        let second = c.next_dispatch(t0 + Duration::from_millis(80)).unwrap();
        written.push(second);
        let ev2 = c.complete(second, Ok(()), t0 + Duration::from_millis(90));
        assert_eq!(ev2, Some(SliderEvent::Applied { value: 0.85, latest: true }));
        assert_eq!(written, vec![0.4, 0.85]);
    }

    #[test]
    fn commit_bypasses_debounce_and_errors_roll_back_honestly() {
        let t0 = Instant::now();
        let mut c = SliderCoalescer::new(Duration::from_millis(50), 0.5);
        c.commit(0.9, t0);
        // Immediate dispatch without waiting 50ms.
        assert_eq!(c.next_dispatch(t0), Some(0.9));
        let ev = c.complete(0.9, Err("I2C timeout".into()), t0 + Duration::from_millis(10));
        assert_eq!(
            ev,
            Some(SliderEvent::Failed {
                rollback: 0.5,
                error: "I2C timeout".into(),
            })
        );
        assert_eq!(c.last_confirmed(), 0.5);

        // Stale error superseded by a newer queued target does NOT roll back.
        c.commit(0.7, t0 + Duration::from_millis(20));
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(20)), Some(0.7));
        c.submit(0.8, t0 + Duration::from_millis(25));
        assert_eq!(
            c.complete(0.7, Err("stale".into()), t0 + Duration::from_millis(30)),
            None
        );
        assert_eq!(c.next_dispatch(t0 + Duration::from_millis(90)), Some(0.8));
    }

    #[test]
    fn async_handle_coalesces_on_background_thread() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::<f32>::new()));
        let c_ref = Arc::clone(&calls);
        let s_ref = Arc::clone(&seen);
        let handle = AsyncSliderHandle::spawn(
            "test-slider",
            Duration::from_millis(25),
            0.2,
            move |v| {
                c_ref.fetch_add(1, Ordering::SeqCst);
                s_ref.lock().unwrap().push(v);
                std::thread::sleep(Duration::from_millis(20));
                Ok(())
            },
        );
        for i in 1..=10 {
            handle.submit(i as f32 / 10.0);
        }
        handle.commit(0.73);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut applied = Vec::new();
        while Instant::now() < deadline {
            for ev in handle.poll_events() {
                if let SliderEvent::Applied { value, latest: true } = ev {
                    applied.push(value);
                }
            }
            if !applied.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(applied, vec![0.73]);
        assert!(calls.load(Ordering::SeqCst) <= 2, "must coalesce burst, ran {}", calls.load(Ordering::SeqCst));
        assert_eq!(seen.lock().unwrap().last().copied(), Some(0.73));
    }
}
