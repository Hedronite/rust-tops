//! Fixed-capacity ring buffer for `#![no_std]` targets.
//!
//! Contract:
//! - Capacity is a compile-time power of two.
//! - `push` overwrites the oldest element when full if `overwrite` is true;
//!   otherwise it returns `Err(Overflow)`.
//! - `pop` returns `None` when empty.
//! - Length never exceeds capacity.

#![cfg_attr(not(feature = "std"), no_std)]

/// Error returned when a full ring is pushed without overwrite enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Overflow {
    /// The ring is full and the caller did not ask to overwrite the oldest item.
    Full,
}

/// Fixed-capacity ring buffer with `N` slots.
#[derive(Debug)]
pub struct Ring<T, const N: usize> {
    buf: [Option<T>; N],
    head: usize,
    len: usize,
}

impl<T, const N: usize> Ring<T, N> {
    /// Return the ring capacity `N`.
    pub const fn cap() -> usize {
        N
    }

    /// Create an empty ring.
    ///
    /// # Panics
    ///
    /// Debug builds assert that `N` is a non-zero power of two.
    pub fn new() -> Self {
        // N must be a power of two and non-zero for wrap to stay branch-light.
        debug_assert!(
            N > 0 && N.is_power_of_two(),
            "N must be non-zero power of two"
        );
        Self {
            buf: [(); N].map(|_| None),
            head: 0,
            len: 0,
        }
    }

    /// Return the number of stored items.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Return whether the ring stores no items.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Return whether the ring is at capacity.
    pub fn is_full(&self) -> bool {
        self.len == N
    }

    /// Append `item`, overwriting the oldest item when full if `overwrite` is true.
    ///
    /// # Errors
    ///
    /// Returns [`Overflow::Full`] when the ring is full and `overwrite` is false.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "fixture API uses one overwrite flag to exercise both ring modes"
    )]
    pub fn push(&mut self, item: T, overwrite: bool) -> Result<(), Overflow> {
        if self.len == N {
            if !overwrite {
                return Err(Overflow::Full);
            }
            let idx = self.head;
            let Some(slot) = self.buf.get_mut(idx) else {
                return Err(Overflow::Full);
            };
            *slot = Some(item);
            self.head = (self.head + 1) & (N - 1);
            return Ok(());
        }
        let idx = (self.head + self.len) & (N - 1);
        let Some(slot) = self.buf.get_mut(idx) else {
            return Err(Overflow::Full);
        };
        *slot = Some(item);
        self.len += 1;
        Ok(())
    }

    /// Remove and return the oldest item, or `None` when empty.
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let idx = self.head;
        self.head = (self.head + 1) & (N - 1);
        self.len -= 1;
        self.buf.get_mut(idx).and_then(Option::take)
    }
}

impl<T, const N: usize> Default for Ring<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_fifo() {
        let mut r: Ring<u8, 4> = Ring::new();
        r.push(1, false).unwrap();
        r.push(2, false).unwrap();
        assert_eq!(r.pop(), Some(1));
        assert_eq!(r.pop(), Some(2));
        assert_eq!(r.pop(), None);
    }

    #[test]
    fn overflow_without_overwrite() {
        let mut r: Ring<u8, 2> = Ring::new();
        r.push(1, false).unwrap();
        r.push(2, false).unwrap();
        assert_eq!(r.push(3, false), Err(Overflow::Full));
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn overwrite_drops_oldest() {
        let mut r: Ring<u8, 2> = Ring::new();
        r.push(1, false).unwrap();
        r.push(2, false).unwrap();
        r.push(3, true).unwrap();
        assert_eq!(r.pop(), Some(2));
        assert_eq!(r.pop(), Some(3));
    }
}
