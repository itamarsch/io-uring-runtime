use std::{io, marker::PhantomData, sync::Arc};

use super::core::IoUringCore;

/// A handle for publishing submitted I/O operations to the kernel, making them available for processing.
///
/// The `Publisher` commits enqueued operations to the kernel and handles waking up
/// the io_uring if necessary. It is not `Sync`, so it should be used from a single thread.
pub struct Publisher {
    core: Arc<IoUringCore>,
    _not_sync: PhantomData<*mut ()>,
}

impl Publisher {
    pub(super) fn new(core: Arc<IoUringCore>) -> Publisher {
        Publisher {
            core,
            _not_sync: PhantomData,
        }
    }

    /// Publishes all submitted I/O operations to the kernel and wakes up the io_uring if necessary.
    ///
    /// This method makes all previously submitted operations visible to the kernel
    /// for processing. It may also wake up the kernel thread if the io_uring is
    /// configured for polling.
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if waking up the io_uring fails
    /// Returns false if there was nothing to publish
    pub fn publish(&self) -> io::Result<bool> {
        self.core.wakeup_if_needed()?;

        // SAFETY: `Publisher` is not `Sync`, so `publish` cannot be called
        // concurrently. All invariants required by `publish_sqes` are upheld.
        Ok(unsafe { self.core.publish_sqes() })
    }
}

// SAFETY:
// `Publisher` is not `Sync`, so it cannot be accessed concurrently from
// multiple threads. All operations it exposes assume single-threaded
// use but are safe to perform after moving the `Publisher` to another
// thread. Therefore, it is sound to implement `Send`.
unsafe impl Send for Publisher {}
