use std::{marker::PhantomData, sync::Arc};

use crate::sys::bindings::io_uring_cqe;

use super::core::IoUringCore;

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
