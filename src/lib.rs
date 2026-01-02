pub mod io_uring;
pub mod sys;

#[cfg(test)]
mod tests {
    use std::{
        cell::UnsafeCell,
        fs::File,
        io,
        os::fd::{AsRawFd, IntoRawFd},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        thread::spawn,
    };

    use zerocopy::FromZeros;

    use super::*;
    use crate::sys::{IOUringSqe, bindings::IORING_OP_READ};
    use std::collections::HashSet;

    #[test]
    fn multi_thread_submit_test() -> io::Result<()> {
        const NUM_THREADS: usize = 16;
        const SUBMISSIONS_PER_THREAD: usize = 10_000;
        const BUFFER_SIZE: usize = 1024;
        const TOTAL_SUBMISSIONS: usize = NUM_THREADS * SUBMISSIONS_PER_THREAD;

        let io_uring = io_uring::io_uring(1 << 15)?;
        let consumer = io_uring.consumer;
        let publisher = io_uring.publisher;
        let submitter = io_uring.submitter;

        let completions = Arc::new(Mutex::new(Vec::new()));
        let user_data_counter = Arc::new(AtomicUsize::new(0));

        // Channel to send buffers back
        let (tx, rx) = std::sync::mpsc::channel();

        // Submitter threads
        let mut submitter_handles = vec![];
        for _ in 0..NUM_THREADS {
            let s = submitter.clone();
            let udc = user_data_counter.clone();
            let tx = tx.clone();
            let handle = spawn(move || -> io::Result<()> {
                let mut sqe = IOUringSqe::new_zeroed();
                let f = File::open("/dev/random")?.into_raw_fd();
                let buf: Box<UnsafeCell<[u8; BUFFER_SIZE]>> =
                    Box::new(UnsafeCell::new([0; BUFFER_SIZE]));
                for _ in 0..SUBMISSIONS_PER_THREAD {
                    let user_data = udc.fetch_add(1, Ordering::SeqCst) as u64;
                    sqe.opcode = IORING_OP_READ as u8;
                    sqe.fd = f.as_raw_fd();

                    sqe.addr = unsafe { &*buf.get() }.as_ptr() as u64;
                    sqe.len = BUFFER_SIZE as u32;
                    sqe.off = 0;
                    sqe.user_data = user_data;
                    s.submit_raw(sqe);
                }
                // Send buffer back to keep it alive
                tx.send(buf).unwrap();
                Ok(())
            });
            submitter_handles.push(handle);
        }

        // Channel to stop publisher
        let finished = Arc::new(AtomicBool::new(false));
        // Publisher thread
        let p_finished = finished.clone();
        let _publisher_handle = spawn(move || -> io::Result<()> {
            loop {
                _ = publisher.publish()?;
                if p_finished.load(Ordering::Relaxed) {
                    break Ok(());
                }
                std::thread::yield_now();
            }
        });

        // Consumer thread
        let c = consumer;
        let comp = completions.clone();
        let consumer_handle = spawn(move || {
            let mut comp_lock = comp.lock().unwrap();
            loop {
                let cqes = c.read_cqes();
                if !cqes.is_empty() {
                    comp_lock.extend(cqes);

                    if comp_lock.len() >= TOTAL_SUBMISSIONS {
                        break;
                    }
                }
            }
        });

        let mut buffers = vec![];
        for _ in 0..NUM_THREADS {
            buffers.push(rx.recv().unwrap());
        }

        for h in submitter_handles {
            h.join().unwrap()?;
        }
        consumer_handle.join().unwrap();

        finished.store(true, Ordering::Relaxed);
        _ = _publisher_handle.join().unwrap();

        let comp = completions.lock().unwrap();

        let mut user_datas = HashSet::new();
        for cqe in comp.iter() {
            if cqe.res < 0 {
                return Err(io::Error::from_raw_os_error(-cqe.res));
            }
            assert_eq!(cqe.res, BUFFER_SIZE as i32);
            assert!(user_datas.insert(cqe.user_data));
        }

        let mut expected = (0..TOTAL_SUBMISSIONS as u64).collect::<HashSet<_>>();
        for cqe in comp.iter() {
            assert!(
                expected.remove(&cqe.user_data),
                "Duplicate user_data: {}",
                cqe.user_data
            );
        }
        assert!(
            expected.is_empty(),
            "Missing user_data values: {expected:?}",
        );

        Ok(())
    }
}
