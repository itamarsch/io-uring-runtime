use std::{marker::PhantomData, sync::Arc};

use crate::sys::bindings::io_uring_cqe;

use super::core::IoUringCore;

/// A handle for consuming completed I/O operations from the io_uring completion queue.
///
/// The `Consumer` provides access to completed I/O results. It is not `Sync`,
/// meaning it should be used from a single thread to avoid data races.
pub struct Consumer {
    core: Arc<IoUringCore>,
    _not_sync: PhantomData<*mut ()>,
}

impl Consumer {
    pub(super) fn new(core: Arc<IoUringCore>) -> Consumer {
        Consumer {
            core,
            _not_sync: PhantomData,
        }
    }

    /// Reads all available completed I/O operations from the completion queue.
    ///
    /// This method returns a vector of `io_uring_cqe` structures representing
    /// the completed operations. It is safe to call this method repeatedly
    /// to drain the queue.
    ///
    /// # Returns
    ///
    /// A `Vec<io_uring_cqe>` containing all currently available completion entries.
    /// If no completions are available, an empty vector is returned.
    pub fn read_cqes(&self) -> Vec<io_uring_cqe> {
        // SAFETY: `Publisher` is not `Sync`, so `publish` cannot be called
        // concurrently. All invariants required by `publish_sqes` are upheld.
        unsafe { self.core.read_cqes() }
    }
}

// SAFETY:
// `Consumer` is not `Sync`, so it cannot be accessed concurrently from
// multiple threads. All operations it exposes assume single-threaded
// use but are safe to perform after moving the `Consumer` to another
// thread. Therefore, it is sound to implement `Send`.
unsafe impl Send for Consumer {}
