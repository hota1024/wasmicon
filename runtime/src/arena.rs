//! Bump allocator over the single buffer the port hands in.
//!
//! Instead of `alloc`, the tables a module needs (types, functions, the side
//! table, linear memory and so on) are carved out of this buffer. Nothing is
//! ever freed: to discard a module, the port rebuilds the whole arena.

use crate::error::{Error, Result};

/// Alignment of the region `Arena::alloc_rest` hands out (linear memory).
pub const REST_ALIGN: usize = 16;

/// Bump allocator that only grows forward.
pub struct Arena<'a> {
    buf: &'a mut [u8],
    used: usize,
}

impl<'a> Arena<'a> {
    /// Wraps the buffer received from the port.
    #[must_use]
    pub fn new(buf: &'a mut [u8]) -> Self {
        Arena { buf, used: 0 }
    }

    /// Bytes handed out so far.
    #[must_use]
    pub fn used(&self) -> usize {
        self.used
    }

    /// Total capacity.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    /// Allocates `n` values of `T`, fills every element with `init` and returns the slice.
    ///
    /// Nothing leaves this function uninitialized, so callers can read the slice
    /// safely. `T: Copy` means there is no `Drop`, so never freeing cannot leak.
    pub fn alloc<T: Copy>(&mut self, n: usize, init: T) -> Result<&'a mut [T]> {
        let align = align_of::<T>();
        let size = size_of::<T>();

        let base = self.buf.as_mut_ptr();
        // Alignment is computed on the absolute address (buffer start + used).
        let start = base as usize + self.used;
        let aligned = start
            .checked_next_multiple_of(align)
            .ok_or(Error::OutOfArena)?;
        let pad = aligned - start;
        let bytes = size.checked_mul(n).ok_or(Error::OutOfArena)?;
        let end = self
            .used
            .checked_add(pad)
            .and_then(|u| u.checked_add(bytes))
            .ok_or(Error::OutOfArena)?;
        if end > self.buf.len() {
            return Err(Error::OutOfArena);
        }

        // SAFETY: `aligned` lies inside `buf` (end <= buf.len() was checked above)
        // and is aligned for `T`. Advancing `used` past this region means it is
        // never handed out again. Every element is written before the reference
        // is created, so no uninitialized memory is exposed. The returned
        // lifetime 'a is the lifetime of `buf` itself, and `used` only grows, so
        // the region is not reused while the arena lives.
        let slice = unsafe {
            let ptr = aligned as *mut T;
            for i in 0..n {
                ptr.add(i).write(init);
            }
            core::slice::from_raw_parts_mut(ptr, n)
        };
        self.used = end;
        Ok(slice)
    }

    /// Allocates `n` bytes filled with 0.
    pub fn alloc_bytes(&mut self, n: usize) -> Result<&'a mut [u8]> {
        self.alloc(n, 0u8)
    }

    /// Lends the free part of the arena to `f` as an arena of its own, and
    /// takes it back afterwards: what `f` allocates is free again once `f`
    /// returns and nothing it returned still borrows it.
    ///
    /// For working memory that a pass needs only while it runs: the
    /// validator's stacks and then the JIT compiler's share one scratch
    /// buffer instead of adding up (docs/decisions.md A-14).
    pub fn scope<'s, R>(&'s mut self, f: impl FnOnce(&mut Arena<'s>) -> R) -> R {
        let len = self.buf.len();
        // SAFETY: [used, len) lies inside `buf` and nothing at or after
        // `used` has been handed out. The sub-arena's slices live for `'s`,
        // the borrow of `self`, so this arena hands out nothing (and lends
        // nothing again) while any of them, or a result that keeps them, is
        // alive. `used` is unchanged, so the bytes are reused only after that.
        let rest = unsafe {
            core::slice::from_raw_parts_mut(self.buf.as_mut_ptr().add(self.used), len - self.used)
        };
        f(&mut Arena::new(rest))
    }

    /// Hands out everything that is left. The contents are NOT initialized.
    ///
    /// Used for linear memory. A bump allocator cannot grow an allocation, so
    /// the remainder is handed out last and `memory.grow` only moves the current
    /// page count within it. No further allocation is possible after this call.
    ///
    /// The bytes are not zeroed here because touching the whole arena would
    /// materialize pages that are never used. `instantiate` and `Memory::grow`
    /// zero only the pages that are actually used.
    ///
    /// The region starts on a `REST_ALIGN` boundary (absolute address), so a
    /// guest buffer aligned within linear memory is aligned in the port's
    /// address space too. Ports read flash straight into guest memory only at
    /// word-aligned addresses; without this, the last small allocation before
    /// linear memory (one byte per data segment) decides whether every guest
    /// read takes the fast path. At most `REST_ALIGN - 1` bytes are skipped;
    /// if not even that much is left, the region is empty.
    pub fn alloc_rest(&mut self) -> &'a mut [u8] {
        let len = self.buf.len();
        let start = (self.buf.as_ptr() as usize)
            .checked_add(self.used)
            .and_then(|a| a.checked_next_multiple_of(REST_ALIGN))
            .map_or(len, |a| a - self.buf.as_ptr() as usize)
            .min(len);
        // SAFETY: `used <= start <= len`, so [start, len) lies inside `buf`, and
        // nothing at or after `used` has been handed out. `used` is advanced to
        // the end, so the region is never handed out again. `u8` needs no
        // alignment.
        let slice = unsafe {
            core::slice::from_raw_parts_mut(self.buf.as_mut_ptr().add(start), len - start)
        };
        self.used = len;
        slice
    }
}
