use std::{
    cell::UnsafeCell,
    fs::File,
    io,
    os::fd::{AsRawFd, IntoRawFd},
    sync::Arc,
    thread::spawn,
};

use zerocopy::FromZeros;

use crate::{
    io_uring::IoUring,
    sys::{
        IOUringSqe,
        bindings::{IORING_OP_READ, io_uring_sqe},
    },
};

mod io_uring;
mod sys;

fn main() -> io::Result<()> {
    assert_eq!(size_of::<IOUringSqe>(), size_of::<io_uring_sqe>());
    assert_eq!(align_of::<IOUringSqe>(), align_of::<io_uring_sqe>());

    let t1_ring = Arc::new(IoUring::new()?);
    let t2_ring = t1_ring.clone();
    let t3_ring = t1_ring.clone();

    let t1 = spawn(move || -> io::Result<()> {
        let ring = t1_ring.clone();
        let mut sqe = IOUringSqe::new_zeroed();
        let f = File::open("/dev/random")?.into_raw_fd();
        let buf: UnsafeCell<[u8; 1024]> = UnsafeCell::new([0; 1024]);
        loop {
            for i in 0..1024 {
                sqe.opcode = IORING_OP_READ as u8;
                sqe.fd = f.as_raw_fd();
                // Okay to get, only reading metadata, we own the buffer
                sqe.addr = unsafe { &*buf.get() }.as_ptr() as u64;
                sqe.len = unsafe { &*buf.get() }.len() as u32;
                sqe.off = i;
                sqe.user_data = i;
                ring.reserve_sqe(sqe);
            }
            // std::thread::sleep(Duration::from_millis(10));
        }
    });

    _ = spawn(move || {
        loop {
            t2_ring.wakeup_if_needed().unwrap();
            t2_ring.publish_sqes();
        }
    });

    _ = spawn(move || {
        loop {
            let cqes = t3_ring.read_cqes();
            println!("{:?}", cqes.len());
        }
    });

    t1.join().unwrap().unwrap();
    Ok(())
}
