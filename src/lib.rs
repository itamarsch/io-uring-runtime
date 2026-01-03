mod core;
pub mod sys;

mod consumer;
mod publisher;
mod submitter;
#[cfg(test)]
mod tests;

use std::{io, sync::Arc};

pub use consumer::Consumer;
pub use publisher::Publisher;
pub use submitter::Submitter;

/// The main io_uring instance, providing handles for submitting, publishing, and consuming I/O operations.
///
/// This struct encapsulates the three main components needed to interact with an io_uring ring:
/// - A `Submitter` for enqueueing I/O requests.
/// - A `Publisher` for committing requests to the kernel.
/// - A `Consumer` for retrieving completed I/O results.
pub struct IoUring {
    pub consumer: Consumer,
    pub publisher: Publisher,
    pub submitter: Submitter,
}

/// Creates a new io_uring instance with default parameters.
///
/// This function initializes an io_uring ring with a fixed queue depth and enables single-mmap mode
/// for efficient memory usage. It returns an `IoUring` struct containing handles for all operations.
///
/// # Errors
///
/// Returns an `io::Error` if the io_uring setup fails, such as due to insufficient permissions
/// or unsupported kernel features.
///
/// # Examples
///
/// ```rust
/// use io_uring::io_uring;
///
/// let io_uring = io_uring(1 << 15)?;
/// // Use io_uring.consumer, io_uring.publisher, io_uring.submitter
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn io_uring(queue_depth: u32) -> io::Result<IoUring> {
    #[allow(clippy::arc_with_non_send_sync)]
    let core = Arc::new(core::IoUringCore::new(queue_depth)?);
    Ok(IoUring {
        consumer: Consumer::new(core.clone()),
        publisher: Publisher::new(core.clone()),
        submitter: Submitter::new(core),
    })
}
