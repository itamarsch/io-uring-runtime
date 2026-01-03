use std::{os::fd::AsRawFd, sync::Arc};

use zerocopy::FromZeros;

use crate::sys::{IOUringSqe, bindings::IORING_OP_READ};

use super::core::IoUringCore;

/// A handle for submitting I/O operations to the io_uring submission queue.
///
/// The `Submitter` allows multiple threads to concurrently enqueue I/O requests.
/// It is `Send` and `Sync`, making it safe to share across threads.
///
/// All submission
/// methods simply copy the provided arguments into an SQE and do not
/// perform any lifetime, ownership, or aliasing checks.
///
/// # Safety and external contracts
///
/// All `submit_*` methods on `Submitter` rely on *external* safety
/// contracts that are enforced by the caller, typically an async runtime.
///
/// In particular, the caller must ensure that:
/// - Any pointers passed to submission methods remain valid and accessible
///   until the kernel has completed the operation and the corresponding CQE
///   has been observed.
/// - File descriptors remain open for the duration of the operation.
/// - Memory passed to the kernel is appropriately aligned and writable or
///   readable as required by the operation.
///
/// Violating these requirements does not cause undefined behavior in Rust,
/// but may result in kernel errors, memory corruption, or process termination.
#[derive(Clone)]
pub struct Submitter {
    core: Arc<IoUringCore>,
}

impl Submitter {
    pub(super) fn new(core: Arc<IoUringCore>) -> Submitter {
        Submitter { core }
    }

    pub fn submit_read(
        &self,
        fd: &impl AsRawFd,
        buf: *mut u8,
        len: usize,
        offset: usize,
        user_data: u64,
    ) {
        let mut sqe = IOUringSqe::new_zeroed();
        sqe.opcode = IORING_OP_READ as u8;
        sqe.fd = fd.as_raw_fd();
        sqe.addr = buf as u64;
        sqe.len = len as u32;
        sqe.off = offset as u64;
        sqe.user_data = user_data;
        self.submit_raw(sqe);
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
