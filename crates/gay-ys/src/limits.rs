//! The limits of running code: every step is counted, and every so many steps the clock and
//! the memory are looked at, so an endless loop or a runaway allocation is stopped.

use crate::eval::{err, R};
use std::cell::Cell;

/// Steps (calls, loop rounds, lazy items) between looks at the clock.
const FUEL: u32 = 1 << 16;

/// Why the running call was stopped (see [`stop_reason`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It ran past its time limit (an endless loop?).
    Time,
    /// The program's memory went past `mem`'s limit while it ran.
    Memory,
}

thread_local! {
    static FUEL_LEFT: Cell<u32> = const { Cell::new(FUEL) };
    /// All the fuel handed out so far: what is not left of it was spent (see [`steps`]).
    static FUEL_GIVEN: Cell<u64> = const { Cell::new(FUEL as u64) };
    static CLOCK: Cell<Option<fn() -> f64>> = const { Cell::new(None) };
    /// When the running call must end (clock ms), and its limit in ms.
    static DEADLINE: Cell<(f64, f64)> = const { Cell::new((f64::INFINITY, 0.0)) };
    static STOPPED: Cell<Option<Stop>> = const { Cell::new(None) };
    /// Code is running under `with_time_limit`, so the memory limit holds.
    static LIMITED: Cell<bool> = const { Cell::new(false) };
}

/// The clock the time limit reads, in ms. Natively the runtime uses its
/// own; the browser build sets `performance.now`.
pub fn set_clock(clock: fn() -> f64) {
    CLOCK.with(|c| c.set(Some(clock)));
}

/// The time limit's clock (`set_clock`) now, in ms; None without one.
pub fn clock_ms() -> Option<f64> {
    CLOCK.with(|c| c.get()).map(|clock| clock())
}

/// Run `f` with a time limit: code still running after `ms` stops with an
/// error that `try` can't catch, so an endless loop can't freeze the engine
/// or the browser tab. Without a clock there is no time limit. Code run
/// here also stops, the same way, when the program's memory goes past the
/// limit `mem::set_limit` set (see [`crate::mem`]).
pub fn with_time_limit<T>(ms: f64, f: impl FnOnce() -> T) -> T {
    let outer = DEADLINE.with(|d| d.get());
    if let Some(clock) = CLOCK.with(|c| c.get()) {
        let mine = (clock() + ms).min(outer.0);
        DEADLINE.with(|d| d.set((mine, if mine < outer.0 { ms } else { outer.1 })));
    }
    let was = STOPPED.with(|s| s.replace(None));
    let was_limited = LIMITED.with(|l| l.replace(true));
    struct Restore((f64, f64), Option<Stop>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEADLINE.with(|d| d.set(self.0));
            STOPPED.with(|s| s.set(self.1));
            LIMITED.with(|l| l.set(self.2));
        }
    }
    let _restore = Restore(outer, was, was_limited);
    f()
}

/// Count one step; every `FUEL` steps, look at the clock (and the memory).
#[inline]
pub fn spend() -> R<()> {
    let left = FUEL_LEFT.with(|f| f.get());
    if left > 0 {
        FUEL_LEFT.with(|f| f.set(left - 1));
        return Ok(());
    }
    // One of the new ones is this step's.
    FUEL_LEFT.with(|f| f.set(FUEL - 1));
    FUEL_GIVEN.with(|g| g.set(g.get() + u64::from(FUEL)));
    out_of_time()
}

/// The steps this thread has counted so far. The same code on the same data takes the same
/// number of steps on every machine, so two calls around some work measure it without a clock.
/// The steps are the calls of the program's own functions, the rounds of its loops and the items
/// of endless lists; a native function counts nothing for the data it goes through.
pub fn steps() -> u64 {
    FUEL_GIVEN.with(|g| g.get()) - u64::from(FUEL_LEFT.with(|f| f.get()))
}

/// Make the next step look at the clock and the memory (the allocator calls
/// it when the memory goes over the limit). Doesn't allocate.
#[inline]
pub fn look_now() {
    let _ = FUEL_LEFT.try_with(|f| {
        let _ = FUEL_GIVEN.try_with(|g| g.set(g.get() - u64::from(f.get())));
        f.set(0);
    });
}

#[cold]
fn out_of_time() -> R<()> {
    if let Some(why) = STOPPED.with(|s| s.get()) {
        return stop(why);
    }
    if LIMITED.with(|l| l.get()) && crate::mem::over() {
        return stop(Stop::Memory);
    }
    let deadline = DEADLINE.with(|d| d.get()).0;
    if CLOCK
        .with(|c| c.get())
        .is_some_and(|clock| clock() > deadline)
    {
        return stop(Stop::Time);
    }
    Ok(())
}

/// Stop the running call: this error, and every step after it, until the
/// `with_time_limit` it runs in returns.
#[cold]
fn stop(why: Stop) -> R<()> {
    STOPPED.with(|s| s.set(Some(why)));
    // Every step from here on comes back here, so the error is quick.
    look_now();
    match why {
        Stop::Time => {
            // A hosted game's time limit may be under a second (crates/gay/src/host.rs).
            let ms = DEADLINE.with(|d| d.get()).1;
            let after = if ms < 1000.0 { format!("{ms:.0} ms") } else { format!("{:.0} s", ms / 1000.0) };
            err(format!("stopped after {after}: this kept running (an endless loop?)"))
        }
        Stop::Memory => match crate::mem::thread_budget().filter(|_| crate::mem::thread_over()) {
            Some(own) => err(format!(
                "stopped: this call allocated more than its {} MB (a runaway allocation?)",
                crate::mem::mb(own)
            )),
            None => err(format!(
                "stopped: the game's memory went over its limit of {} MB (a runaway allocation?)",
                crate::mem::limit().map_or(0, crate::mem::mb)
            )),
        },
    }
}

/// Before building a collection of `n` items of `each` bytes in one go: an
/// error (as for a runaway allocation) when that would go over the memory
/// limit, so a native like `range` doesn't allocate it all before the next
/// step looks.
pub fn reserve(n: usize, each: usize) -> R<()> {
    if LIMITED.with(|l| l.get()) && crate::mem::would_exceed(n.saturating_mul(each)) {
        return stop(Stop::Memory);
    }
    Ok(())
}

/// Whether the running call was stopped (`try` lets that through).
pub fn stopped() -> bool {
    STOPPED.with(|s| s.get()).is_some()
}

/// Why the running call was stopped, if it was.
pub fn stop_reason() -> Option<Stop> {
    STOPPED.with(|s| s.get())
}
