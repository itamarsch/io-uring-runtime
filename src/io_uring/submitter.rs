use std::sync::Arc;

use crate::sys::IOUringSqe;

use super::core::IoUringCore;

#[derive(Clone)]
pub struct Submitter {
    core: Arc<IoUringCore>,
}

impl Submitter {
    pub(super) fn new(core: Arc<IoUringCore>) -> Submitter {
        Submitter { core }
    }

    pub fn submit(&self, sqe: IOUringSqe) {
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
