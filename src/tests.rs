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

fn spawn_publisher(publisher: Publisher, finished: Arc<AtomicBool>) -> JoinHandle<io::Result<()>> {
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
