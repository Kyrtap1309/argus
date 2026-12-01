//! The progress line of `argus run`, redrawn in place on a terminal.

use std::io::Write;
use std::time::{Duration, Instant};

/// How often the line is redrawn at most.
const REDRAW: Duration = Duration::from_millis(100);

/// A line on standard error counting simulated windows, with the elapsed
/// time and an estimate of the time left. It is cleared when dropped.
pub(crate) struct Progress {
    total: u64,
    done: u64,
    started: Instant,
    drawn: Option<Instant>,
    /// The length of the line on screen, to blank it out.
    width: usize,
}

impl Progress {
    /// A progress line for `total` windows, drawn at once.
    pub(crate) fn start(total: u64) -> Self {
        let mut progress = Self {
            total,
            done: 0,
            started: Instant::now(),
            drawn: None,
            width: 0,
        };
        progress.draw();
        progress
    }

    /// Counts one more window as simulated and redraws the line, unless it
    /// was drawn very recently.
    pub(crate) fn window_done(&mut self) {
        self.done = (self.done + 1).min(self.total);
        if self.drawn.is_none_or(|at| at.elapsed() >= REDRAW) {
            self.draw();
        }
    }

    fn draw(&mut self) {
        let elapsed = self.started.elapsed();
        let left = if self.done > 0 && self.done < self.total {
            // The windows take about equally long.
            let ns =
                elapsed.as_nanos() * u128::from(self.total - self.done) / u128::from(self.done);
            let left = Duration::from_nanos(u64::try_from(ns).unwrap_or(u64::MAX));
            format!(", about {} left", clock(left))
        } else {
            String::new()
        };
        let line = format!(
            "simulating: window {} of {}, {} elapsed{left}",
            self.done,
            self.total,
            clock(elapsed)
        );
        let pad = self.width.saturating_sub(line.chars().count());
        self.width = line.chars().count();
        // A failed write to the terminal is not worth stopping the run for.
        let _ = write!(std::io::stderr(), "\r{line}{:pad$}", "");
        self.drawn = Some(Instant::now());
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let _ = write!(std::io::stderr(), "\r{:width$}\r", "", width = self.width);
    }
}

/// `d` as `m:ss`, or `h:mm:ss` from an hour on.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_like_a_stopwatch() {
        assert_eq!(clock(Duration::from_millis(400)), "0:00");
        assert_eq!(clock(Duration::from_secs(42)), "0:42");
        assert_eq!(clock(Duration::from_secs(125)), "2:05");
        assert_eq!(clock(Duration::from_secs(3 * 3600 + 7)), "3:00:07");
    }
}
