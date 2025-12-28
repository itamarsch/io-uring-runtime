use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, IntoRawFd},
};

use zerocopy::FromZeros;

use crate::{
    io_uring::IoUring,
    sys::{
        IOUringSqe,
        bindings::{IORING_OP_NOP, IORING_OP_READ, io_uring_sqe},
    },
};

mod io_uring;
mod sys;

fn main() -> io::Result<()> {
    assert_eq!(size_of::<IOUringSqe>(), size_of::<io_uring_sqe>());
    assert_eq!(align_of::<IOUringSqe>(), align_of::<io_uring_sqe>());

    let ring = IoUring::new()?;
    let mut sqe = IOUringSqe::new_zeroed();
    let mut buf: [u8; 1024] = [0; 1024];

    let f = File::open("/proc/self/maps")?.into_raw_fd();
    for i in (0..).step_by(1024) {
        sqe.opcode = IORING_OP_READ as u8;
        sqe.fd = f.as_raw_fd();
        sqe.addr = buf.as_ptr() as u64;
        sqe.len = buf.len() as u32;
        sqe.off = i;
        sqe.user_data = i;

        let i = ring.submit_sqe(sqe)?;
        let cqe = ring.read_cqe().unwrap();
        print!("{}", str::from_utf8(&buf[..cqe.res as usize]).unwrap());
        if cqe.res < 1024 {
            break;
        }
    }

    Ok(())
}
