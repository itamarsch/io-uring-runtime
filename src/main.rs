use std::{
    cell::UnsafeCell,
    fs::File,
    io,
    os::fd::{AsRawFd, IntoRawFd},
    thread::spawn,
    time::Duration,
};

use zerocopy::FromZeros;

use crate::sys::{
    IOUringSqe,
    bindings::{IORING_OP_READ, io_uring_sqe},
};

mod io_uring;
mod sys;

fn main() -> io::Result<()> {
    assert_eq!(size_of::<IOUringSqe>(), size_of::<io_uring_sqe>());
    assert_eq!(align_of::<IOUringSqe>(), align_of::<io_uring_sqe>());

    let (consumer, publisher, submitter) = io_uring::io_uring()?;

    let s1 = submitter.clone();
    let t1 = spawn(move || -> io::Result<()> {
        let mut sqe = IOUringSqe::new_zeroed();
        let f = File::open("/dev/random")?.into_raw_fd();
        let buf: UnsafeCell<[u8; 1024]> = UnsafeCell::new([0; 1024]);
        loop {
            for i in 0..1024 {
                sqe.opcode = IORING_OP_READ as u8;
                sqe.fd = f.as_raw_fd();
                // Okay to get, only reading metadata, we own the buffer, pointer
                sqe.addr = unsafe { &*buf.get() }.as_ptr() as u64;
                sqe.len = unsafe { &*buf.get() }.len() as u32;
                sqe.off = i;
                sqe.user_data = i;
                s1.submit(sqe);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });

    _ = spawn(move || {
        loop {
            publisher.publish().unwrap();
        }
    });

    _ = spawn(move || {
        loop {
            let cqes = consumer.read_cqes();
            println!("{:?}", cqes.len());
        }
    });

    t1.join().unwrap().unwrap();
    Ok(())
}
