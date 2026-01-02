use std::{io, marker::PhantomData, sync::Arc};

use super::core::IoUringCore;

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

    pub fn publish(&self) -> io::Result<()> {
        self.core.wakeup_if_needed()?;

        // SAFETY: `Publisher` is not `Sync`, so `publish` cannot be called
        // concurrently. All invariants required by `publish_sqes` are upheld.
        unsafe {
            self.core.publish_sqes();
        }
        Ok(())
    }
}

// SAFETY:
// `Publisher` is not `Sync`, so it cannot be accessed concurrently from
// multiple threads. All operations it exposes assume single-threaded
// use but are safe to perform after moving the `Publisher` to another
// thread. Therefore, it is sound to implement `Send`.
unsafe impl Send for Publisher {}
