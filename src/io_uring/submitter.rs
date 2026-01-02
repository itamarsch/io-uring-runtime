use std::sync::Arc;

use crate::sys::IOUringSqe;

use super::core::IoUringCore;

/// A handle for submitting I/O operations to the io_uring submission queue.
///
/// The `Submitter` allows multiple threads to concurrently enqueue I/O requests.
/// It is `Send` and `Sync`, making it safe to share across threads.
#[derive(Clone)]
pub struct Submitter {
    core: Arc<IoUringCore>,
}

impl Submitter {
    pub(super) fn new(core: Arc<IoUringCore>) -> Submitter {
        Submitter { core }
    }

    /// Submits an I/O operation to the submission queue.
    ///
    /// This method reserves space in the submission queue and copies the provided
    /// `IOUringSqe` into it. The operation is not yet visible to the kernel until
    /// `Publisher::publish` is called.
    ///
    /// Blocks if the queue is full.
    pub fn submit_raw(&self, sqe: IOUringSqe) {
        self.core.reserve_sqe(sqe);
    }
}

// SAFETY:
// `Submitter` is a thin handle over `IoUringCore` that only exposes
// `reserve_sqe`. `reserve_sqe` is explicitly designed to be safe under
// concurrent calls from multiple threads and internally synchronizes
// all shared state using atomics. `Submitter` does not provide any
// operations that publish SQ tails, wake the ring, or otherwise require
// single-threaded access.
//
// Therefore, it is sound for `Submitter` to be `Send` and `Sync`.
unsafe impl Send for Submitter {}
unsafe impl Sync for Submitter {}
