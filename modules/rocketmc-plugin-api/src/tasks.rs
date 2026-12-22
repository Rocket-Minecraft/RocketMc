//! Bukkit-style task helpers (`runTask`, `runTaskLater`, `runTaskTimer`, ...)
//! built on top of the low-level [`scheduler`](crate::scheduler).
//!
//! All tasks run on the server's main tick loop (20 ticks = 1 second).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::tasks;
//!
//! // run once, next tick
//! tasks::run_task(|server| { /* ... */ });
//! // run 5 times, once per second, then stop automatically
//! let handle = tasks::run_timer_limited(20, 20, 5, |_server, run| {
//!     tracing::info!("run #{run}");
//! });
//! handle.cancel(); // or cancel early
//! // 10 second countdown
//! tasks::run_countdown(10, |_s, left| tracing::info!("{left}..."), |_s| tracing::info!("go!"));
//! ```

use crate::{
    Server,
    scheduler::{cancel_task, schedule_delayed_task, schedule_repeating_task},
};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// Handle to a scheduled task (Bukkit's `BukkitTask`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskHandle(u32);

impl TaskHandle {
    /// The scheduler id of this task.
    #[must_use]
    pub const fn id(self) -> u32 {
        self.0
    }

    /// Cancels the task. Cancelling an already finished task is harmless.
    pub fn cancel(self) {
        cancel_task(self.0);
    }
}

/// Runs `f` once on the next tick.
pub fn run_task<F>(f: F) -> TaskHandle
where
    F: Fn(Server) + Send + Sync + 'static,
{
    run_later(1, f)
}

/// Runs `f` once after `delay_ticks` ticks.
pub fn run_later<F>(delay_ticks: u64, f: F) -> TaskHandle
where
    F: Fn(Server) + Send + Sync + 'static,
{
    TaskHandle(schedule_delayed_task(delay_ticks, f))
}

/// Runs `f` repeatedly, first after `delay_ticks`, then every `period_ticks`.
pub fn run_timer<F>(delay_ticks: u64, period_ticks: u64, f: F) -> TaskHandle
where
    F: Fn(Server) + Send + Sync + 'static,
{
    TaskHandle(schedule_repeating_task(delay_ticks, period_ticks, f))
}

/// What a limited timer should do on one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimerStep {
    /// Run the callback with this 1-based run number and keep going.
    Run(u32),
    /// Run the callback with this 1-based run number, then cancel.
    RunLast(u32),
    /// Already finished: just cancel.
    Stop,
}

pub(crate) fn timer_step(counter: &AtomicU32, times: u32) -> TimerStep {
    let run = counter.fetch_add(1, Ordering::SeqCst).saturating_add(1);
    if run > times {
        TimerStep::Stop
    } else if run == times {
        TimerStep::RunLast(run)
    } else {
        TimerStep::Run(run)
    }
}

const UNSET: u32 = u32::MAX;

fn cancel_self(id: &AtomicU32) {
    let id = id.load(Ordering::SeqCst);
    if id != UNSET {
        cancel_task(id);
    }
}

/// Runs `f(server, run_number)` `times` times (run numbers start at 1) and then cancels itself.
pub fn run_timer_limited<F>(delay_ticks: u64, period_ticks: u64, times: u32, f: F) -> TaskHandle
where
    F: Fn(Server, u32) + Send + Sync + 'static,
{
    let id = Arc::new(AtomicU32::new(UNSET));
    let counter = Arc::new(AtomicU32::new(0));
    let task_id = Arc::clone(&id);
    let handle =
        schedule_repeating_task(delay_ticks, period_ticks, move |server| {
            match timer_step(&counter, times) {
                TimerStep::Run(run) => f(server, run),
                TimerStep::RunLast(run) => {
                    f(server, run);
                    cancel_self(&task_id);
                }
                TimerStep::Stop => cancel_self(&task_id),
            }
        });
    id.store(handle, Ordering::SeqCst);
    if times == 0 {
        cancel_task(handle);
    }
    TaskHandle(handle)
}

/// Counts down from `seconds`, calling `on_tick(server, seconds_left)` once per second
/// (`seconds`, `seconds - 1`, ..., `1`) and finally `on_finish(server)`, then cancels itself.
pub fn run_countdown<T, D>(seconds: u32, on_tick: T, on_finish: D) -> TaskHandle
where
    T: Fn(Server, u32) + Send + Sync + 'static,
    D: Fn(Server) + Send + Sync + 'static,
{
    // `seconds` ticks followed by one finishing call.
    let total = seconds.saturating_add(1);
    run_timer_limited(0, 20, total, move |server, run| {
        if run <= seconds {
            on_tick(server, seconds - run + 1);
        } else {
            on_finish(server);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_timer_steps() {
        let counter = AtomicU32::new(0);
        assert_eq!(timer_step(&counter, 3), TimerStep::Run(1));
        assert_eq!(timer_step(&counter, 3), TimerStep::Run(2));
        assert_eq!(timer_step(&counter, 3), TimerStep::RunLast(3));
        assert_eq!(timer_step(&counter, 3), TimerStep::Stop);
    }

    #[test]
    fn single_run_is_last() {
        let counter = AtomicU32::new(0);
        assert_eq!(timer_step(&counter, 1), TimerStep::RunLast(1));
    }

    #[test]
    fn zero_times_stops_immediately() {
        let counter = AtomicU32::new(0);
        assert_eq!(timer_step(&counter, 0), TimerStep::Stop);
    }
}
