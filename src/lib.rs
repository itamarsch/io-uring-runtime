mod core;
pub mod sys;

mod consumer;
mod publisher;
mod submitter;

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

#[cfg(test)]
mod tests {

    use std::{
        cell::UnsafeCell,
        collections::HashSet,
        fs::File,
        io,
        os::fd::AsRawFd,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc,
        },
        thread::{self, JoinHandle},
    };

    use zerocopy::FromZeros;

    use crate::{
        Consumer, Publisher, Submitter, io_uring,
        sys::{
            IOUringSqe,
            bindings::{IORING_OP_READ, io_uring_cqe},
        },
    };

    const NUM_THREADS: usize = 16;
    const SUBMISSIONS_PER_THREAD: usize = 10_000;
    const BUFFER_SIZE: usize = 1024;
    const TOTAL_SUBMISSIONS: usize = NUM_THREADS * SUBMISSIONS_PER_THREAD;

    type Buffer = Box<UnsafeCell<[u8; BUFFER_SIZE]>>;
    type BufferKeepAlive = (Buffer, File);

    fn spawn_submitter(
        submitter: Submitter,
        user_data: Arc<AtomicUsize>,
        tx: mpsc::Sender<BufferKeepAlive>,
    ) -> JoinHandle<io::Result<()>> {
        thread::spawn(move || {
            let mut sqe = IOUringSqe::new_zeroed();
            let file = File::open("/dev/random")?;
            let buffer: Buffer = Box::new(UnsafeCell::new([0; BUFFER_SIZE]));

            for _ in 0..SUBMISSIONS_PER_THREAD {
                let ud = user_data.fetch_add(1, Ordering::Relaxed) as u64;

                sqe.opcode = IORING_OP_READ as u8;
                sqe.fd = file.as_raw_fd();
                sqe.addr = unsafe { &*buffer.get() }.as_ptr() as u64;
                sqe.len = BUFFER_SIZE as u32;
                sqe.off = 0;
                sqe.user_data = ud;

                submitter.submit_raw(sqe);
            }

            // Keep buffer + fd alive
            tx.send((buffer, file)).unwrap();
            Ok(())
        })
    }

    fn spawn_publisher(
        publisher: Publisher,
        finished: Arc<AtomicBool>,
    ) -> JoinHandle<io::Result<()>> {
        thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                _ = publisher.publish()?;
                thread::yield_now();
            }
            Ok(())
        })
    }

    fn spawn_consumer(
        consumer: Consumer,
        completions: Arc<Mutex<Vec<io_uring_cqe>>>,
    ) -> JoinHandle<()> {
        thread::spawn(move || {
            let mut out = completions.lock().unwrap();

            loop {
                let cqes = consumer.read_cqes();
                if !cqes.is_empty() {
                    out.extend(cqes);

                    if out.len() >= TOTAL_SUBMISSIONS {
                        break;
                    }
                }
            }
        })
    }

    #[test]
    fn multi_thread_submit_test() -> io::Result<()> {
        let ring = io_uring(1 << 15)?;

        let completions = Arc::new(Mutex::new(Vec::new()));
        let user_data = Arc::new(AtomicUsize::new(0));

        let (tx, rx) = mpsc::channel::<BufferKeepAlive>();

        let submitter_handles: Vec<_> = (0..NUM_THREADS)
            .map(|_| spawn_submitter(ring.submitter.clone(), user_data.clone(), tx.clone()))
            .collect();

        let finished = Arc::new(AtomicBool::new(false));
        let publisher_handle = spawn_publisher(ring.publisher, finished.clone());
        let consumer_handle = spawn_consumer(ring.consumer, completions.clone());

        let _buffers: Vec<_> = (0..NUM_THREADS).map(|_| rx.recv().unwrap()).collect();

        for h in submitter_handles {
            h.join().unwrap()?;
        }

        consumer_handle.join().unwrap();
        finished.store(true, Ordering::Relaxed);
        publisher_handle.join().unwrap()?;

        /* ---- validate ---- */

        validate_completions(&completions.lock().unwrap())?;

        Ok(())
    }

    /* =========================
     * Validation
     * ========================= */

    fn validate_completions(cqes: &[io_uring_cqe]) -> io::Result<()> {
        let mut seen = HashSet::new();
        let mut expected = (0..TOTAL_SUBMISSIONS as u64).collect::<HashSet<_>>();

        for cqe in cqes {
            if cqe.res < 0 {
                return Err(io::Error::from_raw_os_error(-cqe.res));
            }

            assert_eq!(cqe.res, BUFFER_SIZE as i32);
            assert!(seen.insert(cqe.user_data));
            assert!(expected.remove(&cqe.user_data));
        }

        assert!(
            expected.is_empty(),
            "Missing user_data values: {expected:?}"
        );

        Ok(())
    }
}
