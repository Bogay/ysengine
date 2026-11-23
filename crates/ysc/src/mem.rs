//! The memory limit for game code: a game whose values grow past it stops
//! with an error (like an endless loop does, see `eval::with_time_limit`)
//! instead of the operating system killing the process, or the browser the
//! tab, which would lose an editor's unsaved work.
//!
//! What counts is every byte the program has allocated and not yet freed, as
//! [`Counting`] (the program's global allocator) sees it. On the desktop a
//! process runs one game (an editor's hosted games run in processes of
//! their own), so that is the game's memory plus the engine's. In the
//! browser every runtime of a page shares one wasm memory, and so one limit.
//!
//! Only code running under `eval::with_time_limit` is stopped, and only
//! while the count is over the limit: a runaway allocation stops at the
//! next step after it crosses the limit (the allocator makes that step look
//! at it at once), and what it built is freed as the error unwinds. Natives
//! that build a large collection in one go (`range`, `repeat`, string `mul+`)
//! call `eval::reserve` before they start.
//!
//! Without [`Counting`] installed, the count stays 0 and nothing is stopped.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};

/// Bytes allocated and not yet freed (through [`Counting`]), give or take
/// what each thread hasn't added yet (under [`BATCH`]). A thread can free
/// what another allocated before that one adds it, so it can dip below 0.
static LIVE: AtomicIsize = AtomicIsize::new(0);
/// The limit in bytes; `usize::MAX` is none.
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Each thread adds its allocations to [`LIVE`] once they come to this many
/// bytes (either way), so most calls touch no shared atomic: an atomic add
/// on every allocation cost the 5000-entity swarm about 5% per tick.
const BATCH: isize = 64 << 10;

thread_local! {
    /// This thread's bytes not yet in [`LIVE`] (const, no destructor: the
    /// allocator may use it). What a thread holds here when it ends is lost,
    /// at most [`BATCH`] bytes per thread.
    static PENDING: Cell<isize> = const { Cell::new(0) };
}

/// A global allocator that counts the bytes `A` hands out, for the limit:
///
/// ```ignore
/// #[global_allocator]
/// static GLOBAL: ysc::mem::Counting<std::alloc::System> = ysc::mem::Counting(std::alloc::System);
/// ```
pub struct Counting<A>(pub A);

// SAFETY: every call goes to `A` unchanged; the counting around it doesn't
// allocate (atomics, and a const thread-local without a destructor).
unsafe impl<A: GlobalAlloc> GlobalAlloc for Counting<A> {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc(layout) };
        if !p.is_null() {
            add(layout.size() as isize);
        }
        p
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc_zeroed(layout) };
        if !p.is_null() {
            add(layout.size() as isize);
        }
        p
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.0.dealloc(ptr, layout) };
        add(-(layout.size() as isize));
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { self.0.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            add(new_size as isize - layout.size() as isize);
        }
        p
    }
}

#[inline]
fn add(n: isize) {
    let flush = PENDING.try_with(|p| {
        let v = p.get() + n;
        if v.abs() < BATCH {
            p.set(v);
            0
        } else {
            p.set(0);
            v
        }
    });
    match flush {
        Ok(0) => {}
        Ok(v) => to_live(v),
        // The thread is ending: straight to the count.
        Err(_) => to_live(n),
    }
}

#[cold]
fn to_live(n: isize) {
    let now = LIVE.fetch_add(n, Relaxed).wrapping_add(n);
    if n > 0 && now.max(0) as usize > LIMIT.load(Relaxed) {
        crate::eval::look_now();
    }
}

/// Set the limit in bytes (`None`: no limit).
pub fn set_limit(bytes: Option<usize>) {
    LIMIT.store(bytes.unwrap_or(usize::MAX), Relaxed);
}

/// The limit in bytes, if there is one.
pub fn limit() -> Option<usize> {
    Some(LIMIT.load(Relaxed)).filter(|&l| l != usize::MAX)
}

/// Bytes allocated and not freed, as far as [`Counting`] saw (0 without it).
pub fn live() -> usize {
    LIVE.load(Relaxed).max(0) as usize
}

/// Whether the count is over the limit.
pub fn over() -> bool {
    live() > LIMIT.load(Relaxed)
}

/// Whether `more` bytes on top of what is allocated would go over the limit.
pub(crate) fn would_exceed(more: usize) -> bool {
    live().saturating_add(more) > LIMIT.load(Relaxed)
}

/// `bytes` as whole megabytes, for messages.
pub fn mb(bytes: usize) -> usize {
    bytes.div_ceil(1 << 20)
}
