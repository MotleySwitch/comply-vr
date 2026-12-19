use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const DIRTY_BIT: u8 = 0x80;
const INDEX_MASK: u8 = 0x03;

struct SharedSlots<T> {
    slots: [UnsafeCell<T>; 3],
    /// Low 2 bits = currently published middle-slot index (0..=2); bit 7 = dirty flag.
    shared: AtomicU8,
}

// SAFETY: At any instant the three indices (`writer_idx`, `reader_idx`, and `shared & INDEX_MASK`)
// are pairwise distinct. Only `TripleBufferWriter` accesses `slots[writer_idx]`, only
// `TripleBufferReader` accesses `slots[reader_idx]`, and ownership transfers exclusively via
// `AcqRel` atomic swaps on `shared`. `T: Sync` is required because `TripleBufferReader::peek(&self)`
// hands out `&T` from a shared `&TripleBufferReader<T>`.
unsafe impl<T: Send + Sync> Sync for SharedSlots<T> {}
unsafe impl<T: Send> Send for SharedSlots<T> {}

/// Single-producer handle for wait-free snapshot publishing.
pub struct TripleBufferWriter<T> {
    inner: Arc<SharedSlots<T>>,
    back_idx: u8,
}

/// Single-consumer handle for wait-free latest-snapshot reading.
pub struct TripleBufferReader<T> {
    inner: Arc<SharedSlots<T>>,
    front_idx: u8,
}

/// Constructs a wait-free SPSC triple buffer initialized with `initial`.
pub fn triple_buffer<T: Clone>(initial: T) -> (TripleBufferWriter<T>, TripleBufferReader<T>) {
    let inner = Arc::new(SharedSlots {
        slots: [
            UnsafeCell::new(initial.clone()),
            UnsafeCell::new(initial.clone()),
            UnsafeCell::new(initial),
        ],
        shared: AtomicU8::new(1), // slot 0 = writer, slot 1 = shared, slot 2 = reader
    });

    (
        TripleBufferWriter {
            inner: Arc::clone(&inner),
            back_idx: 0,
        },
        TripleBufferReader {
            inner,
            front_idx: 2,
        },
    )
}

impl<T> TripleBufferWriter<T> {
    /// Writes a new snapshot into the writer's private back slot and publishes it atomically.
    pub fn publish(&mut self, value: T) {
        // SAFETY: `back_idx` is exclusively owned by this writer until swapped into `shared`.
        unsafe {
            *self.inner.slots[self.back_idx as usize].get() = value;
        }
        let prev = self
            .inner
            .shared
            .swap(self.back_idx | DIRTY_BIT, Ordering::AcqRel);
        self.back_idx = prev & INDEX_MASK;
    }
}

impl<T> TripleBufferReader<T> {
    /// Swaps in the newest published snapshot if one is available. Returns `true` if updated.
    pub fn update(&mut self) -> bool {
        let current = self.inner.shared.load(Ordering::Acquire);
        if (current & DIRTY_BIT) == 0 {
            return false;
        }
        let prev = self.inner.shared.swap(self.front_idx, Ordering::AcqRel);
        self.front_idx = prev & INDEX_MASK;
        true
    }

    /// Borrows the consumer's current front snapshot (wait-free).
    pub fn peek(&self) -> &T {
        // SAFETY: `front_idx` is exclusively owned by this reader.
        unsafe { &*self.inner.slots[self.front_idx as usize].get() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_and_reads_latest_value_without_blocking() {
        let (mut writer, mut reader) = triple_buffer(0_u32);
        assert!(!reader.update());
        assert_eq!(*reader.peek(), 0);

        writer.publish(1);
        writer.publish(2);
        writer.publish(3);

        assert!(reader.update());
        assert_eq!(*reader.peek(), 3);
        assert!(!reader.update());
    }
}
