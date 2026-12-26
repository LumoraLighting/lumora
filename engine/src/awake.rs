//! Time that goes on while the computer sleeps, and that nobody can set, unlike
//! the clock on the wall.

use std::time::{Duration, Instant};

/// A moment, to say how long ago it was, sleep included.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moment {
    at: Instant,
    /// Of a clock that counts sleep, where [`Instant`] may not.
    boot: Option<Duration>,
}

impl Moment {
    pub(crate) fn now() -> Moment {
        Moment {
            at: Instant::now(),
            boot: since_boot(),
        }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        let slept = self.boot.zip(since_boot());
        let slept = slept.map_or(Duration::ZERO, |(then, now)| now.saturating_sub(then));
        self.at.elapsed().max(slept)
    }
}

/// `CLOCK_BOOTTIME`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn since_boot() -> Option<Duration> {
    let now = nix::time::ClockId::CLOCK_BOOTTIME.now();
    now.ok().map(Duration::from)
}

/// `CLOCK_MONOTONIC_RAW`, which there is `mach_continuous_time`.
#[cfg(target_os = "macos")]
fn since_boot() -> Option<Duration> {
    let clock = nix::time::ClockId::from_raw(nix::libc::CLOCK_MONOTONIC_RAW);
    clock.now().ok().map(Duration::from)
}

/// On Windows [`Instant`] counts sleep. Elsewhere sleep is not seen.
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn since_boot() -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_as_long_ago_as_has_passed() {
        let then = Moment::now();
        std::thread::sleep(Duration::from_millis(20));
        let passed = then.elapsed();
        assert!(passed >= Duration::from_millis(20), "{passed:?}");
    }

    /// The system says in this file how long it is since it started, sleep
    /// included.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_clock_is_the_one_that_counts_sleep() {
        let uptime = std::fs::read_to_string("/proc/uptime").unwrap();
        let uptime: f64 = uptime.split_whitespace().next().unwrap().parse().unwrap();
        let apart = since_boot().unwrap().as_secs_f64() - uptime;
        assert!(apart.abs() < 1.0, "{apart}");
    }
}
