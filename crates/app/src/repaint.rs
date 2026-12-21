//! When engine output may repaint the UI: the first result of a new position at once, everything
//! else at most every [`ENGINE_REPAINT_INTERVAL`].

use std::time::{Duration, Instant};

/// Shortest time between two repaints of ongoing engine output.
pub const ENGINE_REPAINT_INTERVAL: Duration = Duration::from_millis(120);

/// Pure repaint clock for engine output; the caller owns the timer.
#[derive(Debug, Default, Clone, Copy)]
pub struct RepaintThrottle {
    last_paint: Option<Instant>,
    awaiting_first_result: bool,
}

impl RepaintThrottle {
    /// A search of a new position started: its first result skips the throttle.
    pub fn expect_first_result(&mut self) {
        self.awaiting_first_result = true;
    }

    /// No first result is due any more (whole-game analysis, engine gone).
    pub fn forget_first_result(&mut self) {
        self.awaiting_first_result = false;
    }

    #[must_use]
    pub fn is_awaiting_first_result(&self) -> bool {
        self.awaiting_first_result
    }

    /// How long to hold back a repaint requested at `now` (zero = paint now). `has_result` says
    /// whether the newest search has reported a line or ended.
    ///
    /// Until the first result arrives there is nothing new to show, so the repaint waits for it,
    /// for at most one interval.
    pub fn delay(&mut self, now: Instant, has_result: bool) -> Duration {
        if self.awaiting_first_result {
            if has_result {
                self.awaiting_first_result = false;
                return Duration::ZERO;
            }
            return ENGINE_REPAINT_INTERVAL;
        }
        self.last_paint.map_or(Duration::ZERO, |last| {
            ENGINE_REPAINT_INTERVAL.saturating_sub(now.saturating_duration_since(last))
        })
    }

    /// Records a repaint done at `now`.
    pub fn painted(&mut self, now: Instant) {
        self.last_paint = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_repaints_wait_for_the_rest_of_the_interval() {
        let mut throttle = RepaintThrottle::default();
        let start = Instant::now();
        assert_eq!(throttle.delay(start, true), Duration::ZERO);
        throttle.painted(start);
        assert_eq!(
            throttle.delay(start + Duration::from_millis(20), true),
            ENGINE_REPAINT_INTERVAL - Duration::from_millis(20)
        );
        assert_eq!(
            throttle.delay(start + ENGINE_REPAINT_INTERVAL, true),
            Duration::ZERO
        );
    }

    #[test]
    fn first_result_of_a_new_search_skips_the_throttle_once() {
        let mut throttle = RepaintThrottle::default();
        let start = Instant::now();
        throttle.painted(start);
        throttle.expect_first_result();

        // The bare search start has nothing to show yet.
        let soon = start + Duration::from_millis(5);
        assert_eq!(throttle.delay(soon, false), ENGINE_REPAINT_INTERVAL);
        assert!(throttle.is_awaiting_first_result());

        assert_eq!(throttle.delay(soon, true), Duration::ZERO);
        throttle.painted(soon);
        assert!(!throttle.is_awaiting_first_result());
        assert_eq!(throttle.delay(soon, true), ENGINE_REPAINT_INTERVAL);
    }

    #[test]
    fn forgetting_the_first_result_restores_the_normal_pace() {
        let mut throttle = RepaintThrottle::default();
        let start = Instant::now();
        throttle.painted(start);
        throttle.expect_first_result();
        throttle.forget_first_result();
        assert_eq!(throttle.delay(start, true), ENGINE_REPAINT_INTERVAL);
    }
}
