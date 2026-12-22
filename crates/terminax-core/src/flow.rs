//! Backpressure between a Session's reader and the UI.
//!
//! The reader calls [`Flow::produced`] after handing bytes to the UI; it blocks once the
//! unacknowledged total passes `high` and resumes when the UI has acked down to `low`.

use std::sync::{Condvar, Mutex};

pub const HIGH_WATER: usize = 512 * 1024;
pub const LOW_WATER: usize = 128 * 1024;

#[derive(Debug)]
pub struct Flow {
    state: Mutex<State>,
    cv: Condvar,
    high: usize,
    low: usize,
}

#[derive(Debug, Default)]
struct State {
    unacked: usize,
    closed: bool,
}

impl Default for Flow {
    fn default() -> Self {
        Self::new(HIGH_WATER, LOW_WATER)
    }
}

impl Flow {
    pub fn new(high: usize, low: usize) -> Self {
        assert!(low < high, "low water must be below high water");
        Self {
            state: Mutex::default(),
            cv: Condvar::new(),
            high,
            low,
        }
    }

    /// Record `n` bytes sent to the UI. Blocks while the UI is too far behind.
    /// Returns `false` once the flow is closed.
    pub fn produced(&self, n: usize) -> bool {
        let mut s = self.state.lock().unwrap();
        s.unacked += n;
        if s.unacked > self.high {
            s = self
                .cv
                .wait_while(s, |s| s.unacked > self.low && !s.closed)
                .unwrap();
        }
        !s.closed
    }

    /// The UI has parsed `n` more bytes.
    pub fn ack(&self, n: usize) {
        let mut s = self.state.lock().unwrap();
        s.unacked = s.unacked.saturating_sub(n);
        if s.unacked <= self.low {
            self.cv.notify_all();
        }
    }

    /// Wake the reader for good; called when the Session closes.
    pub fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.cv.notify_all();
    }

    pub fn unacked(&self) -> usize {
        self.state.lock().unwrap().unacked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn does_not_block_under_high_water() {
        let f = Flow::new(100, 10);
        assert!(f.produced(60));
        assert!(f.produced(40));
        assert_eq!(f.unacked(), 100);
    }

    #[test]
    fn blocks_over_high_until_acked_to_low() {
        let f = Arc::new(Flow::new(100, 10));
        let done = Arc::new(AtomicBool::new(false));
        let (f2, d2) = (f.clone(), done.clone());
        let t = thread::spawn(move || {
            f2.produced(150);
            d2.store(true, Ordering::SeqCst);
        });
        thread::sleep(Duration::from_millis(50));
        assert!(!done.load(Ordering::SeqCst), "must block above high water");
        f.ack(100); // 50 left, still above low
        thread::sleep(Duration::from_millis(50));
        assert!(
            !done.load(Ordering::SeqCst),
            "hysteresis: must wait for low water"
        );
        f.ack(45); // 5 left
        t.join().unwrap();
        assert!(done.load(Ordering::SeqCst));
    }

    #[test]
    fn close_releases_blocked_reader() {
        let f = Arc::new(Flow::new(100, 10));
        let f2 = f.clone();
        let t = thread::spawn(move || f2.produced(500));
        thread::sleep(Duration::from_millis(20));
        f.close();
        assert!(!t.join().unwrap(), "produced reports closed");
    }

    #[test]
    fn over_ack_saturates() {
        let f = Flow::new(100, 10);
        f.produced(5);
        f.ack(50);
        assert_eq!(f.unacked(), 0);
    }
}
