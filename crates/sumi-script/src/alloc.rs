//! The memory of a script: counted against its heap limit, and refused once its time is up.
//! QuickJS asks whether to stop only between instructions; a built-in that walks a huge structure
//! (`JSON.stringify`, `sort`, `structuredClone`) allocates all the time, so that ends it too.

use rquickjs::allocator::Allocator;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

#[derive(Default)]
pub struct Heap {
    used: AtomicUsize,
    /// 0: none.
    limit: AtomicUsize,
    refused: AtomicBool,
    count: AtomicU64,
}

impl Heap {
    pub fn limit(&self, bytes: usize) {
        self.limit.store(bytes, Relaxed);
        if bytes > 0 {
            self.refused.store(false, Relaxed);
        }
    }

    /// Whether the limit was hit since it was set.
    pub fn refused(&self) -> bool {
        self.refused.load(Relaxed)
    }
}

pub struct ScriptAlloc<F> {
    pub heap: Arc<Heap>,
    /// Whether the script has to end.
    pub over: F,
    pub ended: bool,
}

impl<F: Fn() -> bool> ScriptAlloc<F> {
    fn admits(&mut self, more: usize) -> bool {
        let h = &self.heap;
        let limit = h.limit.load(Relaxed);
        if limit == 0 {
            return true;
        }
        if h.used.load(Relaxed).saturating_add(more) > limit {
            h.refused.store(true, Relaxed);
            return false;
        }
        if h.count.fetch_add(1, Relaxed).is_multiple_of(64) || self.ended {
            self.ended = (self.over)();
        }
        !self.ended
    }

    fn book(&self, p: *mut libc::c_void) -> *mut u8 {
        // SAFETY: null or a live block of malloc.
        let n = unsafe { libc::malloc_usable_size(p) };
        self.heap.used.fetch_add(n, Relaxed);
        p.cast()
    }
}

// SAFETY: plain malloc, with counting.
unsafe impl<F: Fn() -> bool> Allocator for ScriptAlloc<F> {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if !self.admits(size) {
            return std::ptr::null_mut();
        }
        self.book(unsafe { libc::malloc(size) })
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if !self.admits(count.saturating_mul(size)) {
            return std::ptr::null_mut();
        }
        self.book(unsafe { libc::calloc(count, size) })
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        let n = unsafe { libc::malloc_usable_size(ptr.cast()) };
        self.heap.used.fetch_sub(n, Relaxed);
        unsafe { libc::free(ptr.cast()) };
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        let had = unsafe { libc::malloc_usable_size(ptr.cast()) };
        if new_size > had && !self.admits(new_size - had) {
            return std::ptr::null_mut();
        }
        let new = unsafe { libc::realloc(ptr.cast(), new_size) };
        if new.is_null() && new_size > 0 {
            return std::ptr::null_mut();
        }
        self.heap.used.fetch_sub(had, Relaxed);
        self.book(new)
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        unsafe { libc::malloc_usable_size(ptr.cast()) }
    }
}
