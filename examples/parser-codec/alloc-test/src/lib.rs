//! Zero-allocation hot-path proof for the parser-codec exemplar.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

/// A system allocator that counts calls.
struct Counting;

// SAFETY: every method forwards to `System` with the same layout and pointer
// contract, after counting the call.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: forwarding the caller's valid layout to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: forwarding the caller's valid pointer and layout to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: forwarding the caller's valid layout to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: forwarding the caller's valid pointer, layout and size to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[cfg(test)]
mod tests {
    use super::ALLOCATIONS;
    use parser_codec::{decode_frame, decode_varint};
    use std::sync::atomic::Ordering;

    const MAX_U64: [u8; 10] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
    const OVERFLOW: [u8; 10] = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];

    fn allocations<T>(work: impl FnOnce() -> T) -> (T, usize) {
        let before = ALLOCATIONS.load(Ordering::SeqCst);
        let out = work();
        let after = ALLOCATIONS.load(Ordering::SeqCst);
        (out, after.saturating_sub(before))
    }

    #[test]
    fn hot_paths_allocate_nothing() {
        let varint_cases: [&[u8]; 6] = [
            &[0x00],
            &[0xac, 0x02],
            &MAX_U64,
            &[0x80],
            &[0x80, 0x00],
            &OVERFLOW,
        ];
        let mut varint_allocs = 0;
        for input in varint_cases {
            let (result, allocs) = allocations(|| decode_varint(input));
            varint_allocs += allocs;
            let _ = result;
        }
        assert_eq!(
            varint_allocs, 0,
            "decode_varint allocated on {varint_cases:?}"
        );

        let mut frame = Vec::with_capacity(256);
        frame.push(3);
        frame.extend_from_slice(b"abc");
        let frame_cases: [&[u8]; 4] = [&[], &[0], &frame, &[3, b'a']];
        let mut frame_allocs = 0;
        for input in frame_cases {
            let (result, allocs) = allocations(|| decode_frame(input));
            frame_allocs += allocs;
            let _ = result;
        }
        assert_eq!(frame_allocs, 0, "decode_frame allocated on {frame_cases:?}");
    }
}
