//! A global allocator that counts allocations while switched on.
//!
//! Counting is per thread: only allocations made by the thread that called
//! [`start`] are counted, so nothing another thread does can leak in. The
//! benchmarked code is single-threaded.
//!
//! - Count: successful `alloc`, `alloc_zeroed` and `realloc` calls; a
//!   `realloc` is one event whether it grows, shrinks or moves.
//! - Bytes: the size asked of `alloc` and `alloc_zeroed`, and what a
//!   `realloc` grows by (nothing when it shrinks). Freed bytes still count.
//! - Frees and failed allocations are not counted.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Allocations counted between [`start`] and [`stop`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub count: u64,
    pub bytes: u64,
}

impl std::ops::AddAssign for Counts {
    fn add_assign(&mut self, other: Counts) {
        self.count += other.count;
        self.bytes += other.bytes;
    }
}

thread_local! {
    /// `None` while counting is off. Constant-initialized and without a
    /// destructor, so reading it never allocates and never fails.
    static TALLY: Cell<Option<Counts>> = const { Cell::new(None) };
}

/// Starts counting on this thread, from zero.
pub fn start() {
    TALLY.with(|t| t.set(Some(Counts::default())));
}

/// Stops counting on this thread and returns what was counted.
pub fn stop() -> Counts {
    TALLY.with(Cell::take).unwrap_or_default()
}

fn record(bytes: usize) {
    TALLY.with(|t| {
        if let Some(mut c) = t.get() {
            c.count += 1;
            c.bytes += bytes as u64;
            t.set(Some(c));
        }
    });
}

/// The system allocator, counting as described in the module.
pub struct Counting;

// SAFETY: every call is forwarded to `System` unchanged; counting only
// reads and writes a thread-local `Cell`, which doesn't allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `alloc`'s contract, passed on as is.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            record(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as for `alloc`.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            record(layout.size());
        }
        p
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as for `alloc`.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            record(new_size.saturating_sub(layout.size()));
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as for `alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_alloc_and_realloc_growth_only() {
        start();
        let mut v: Vec<u8> = Vec::with_capacity(100); // alloc: 100
        v.reserve_exact(200); // realloc 100 -> 200: +100
        v.shrink_to(10); // realloc 200 -> 10: +0
        let c = stop();
        drop(v);
        assert_eq!(c, Counts { count: 3, bytes: 200 });
    }

    #[test]
    fn off_counts_nothing() {
        let v = vec![0u8; 64];
        drop(v);
        start();
        assert_eq!(stop(), Counts::default());
    }

    #[test]
    fn frees_are_not_counted() {
        let v = vec![0u8; 64];
        start();
        drop(v);
        assert_eq!(stop(), Counts::default());
    }

    #[test]
    fn other_threads_are_not_counted() {
        start();
        std::thread::scope(|s| {
            s.spawn(|| std::hint::black_box(vec![0u8; 1000]));
        });
        let c = stop();
        // The scoped spawn allocates on this thread too, but never the 1000 bytes.
        assert!(c.bytes < 1000, "{c:?}");
    }
}
