//! A minimum gap between requests to one provider, whoever sends them.

use crate::lock::lock;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Callers reserve their turn before sleeping, so concurrent callers never fire together.
pub(crate) struct Pacer {
    gap: Duration,
    next: Mutex<Option<Instant>>,
}

impl Pacer {
    pub(crate) fn new(gap: Duration) -> Self {
        Self {
            gap,
            next: Mutex::new(None),
        }
    }

    /// For tests that are not about pacing.
    #[cfg(test)]
    pub(crate) fn unpaced() -> Self {
        Self::new(Duration::ZERO)
    }

    /// Blocks until the caller's turn.
    pub(crate) fn wait(&self) {
        let now = Instant::now();
        let turn = {
            let mut next = lock(&self.next);
            let turn = next.map_or(now, |slot| slot.max(now));
            *next = Some(turn + self.gap);
            turn
        };
        std::thread::sleep(turn.saturating_duration_since(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_keep_their_distance() {
        let pacer = Pacer::new(Duration::from_millis(20));
        let started = Instant::now();
        for _ in 0..3 {
            pacer.wait();
        }
        assert!(started.elapsed() >= Duration::from_millis(40));
    }
}
