//! Times a piece of work and writes the time down when it is done.

use std::time::{Duration, Instant};

/// Starts timing when created and logs when dropped: at DEBUG normally, at WARN if it took longer than the limit given to
/// [`Timer::warn_over`]. The line is `TIMER <name> took <n>ms`, in the application log (component `timer`).
///
/// ```ignore
/// let _t = logbook::Timer::start("store.save_game").warn_over(Duration::from_millis(200));
/// ```
pub struct Timer {
    name: &'static str,
    started: Instant,
    warn_over: Option<Duration>,
}

impl Timer {
    pub fn start(name: &'static str) -> Timer {
        Timer {
            name,
            started: Instant::now(),
            warn_over: None,
        }
    }

    /// Log at WARN, not DEBUG, if the work takes longer than this.
    pub fn warn_over(mut self, limit: Duration) -> Timer {
        self.warn_over = Some(limit);
        self
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        let took = self.started.elapsed();
        let ms = took.as_millis();
        match self.warn_over {
            Some(limit) if took > limit => {
                tracing::warn!(target: "timer", "TIMER {} took {ms}ms (over {}ms)", self.name, limit.as_millis());
            }
            _ => tracing::debug!(target: "timer", "TIMER {} took {ms}ms", self.name),
        }
    }
}
