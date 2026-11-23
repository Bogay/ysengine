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
//! that build a large collection in one go (`range`, `repeat`) ask
//! [`check`] before they start.
//!
//! Without [`Counting`] installed, the count stays 0 and nothing is stopped.

use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Bytes allocated and not yet freed (through [`Counting`]).
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The limit in bytes; `usize::MAX` is none.
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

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
            grew(layout.size());
        }
        p
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc_zeroed(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.0.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { self.0.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            let old = layout.size();
            if new_size >= old {
                grew(new_size - old);
            } else {
                LIVE.fetch_sub(old - new_size, Relaxed);
            }
        }
        p
    }
}

#[inline]
fn grew(n: usize) {
    let now = LIVE.fetch_add(n, Relaxed).wrapping_add(n);
    if now > LIMIT.load(Relaxed) {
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
    LIVE.load(Relaxed)
}

/// Whether the count is over the limit.
pub fn over() -> bool {
    LIVE.load(Relaxed) > LIMIT.load(Relaxed)
}

/// Whether `more` bytes on top of what is allocated would go over the limit.
pub(crate) fn would_exceed(more: usize) -> bool {
    LIVE.load(Relaxed).saturating_add(more) > LIMIT.load(Relaxed)
}

/// `bytes` as whole megabytes, for messages.
pub fn mb(bytes: usize) -> usize {
    bytes.div_ceil(1 << 20)
}
