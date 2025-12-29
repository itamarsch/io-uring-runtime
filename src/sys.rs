pub mod bindings;
mod io_uring_syscalls;

use std::{
    cell::UnsafeCell,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

pub use io_uring_syscalls::*;
use memmap2::{MmapMut, MmapOptions};

use crate::sys::bindings::{
    IORING_FEAT_SINGLE_MMAP, IORING_OFF_SQ_RING, IORING_OFF_SQES, io_uring_cqe, io_uring_params,
};

#[repr(C)]
#[derive(
    Copy,
    Clone,
    zerocopy_derive::FromBytes,
    zerocopy_derive::IntoBytes,
    zerocopy_derive::Immutable,
    zerocopy_derive::KnownLayout,
)]

pub struct IOUringSqe {
    pub opcode: u8,
    pub flags: u8,
    pub ioprio: u16,
    pub fd: i32,
    pub off: u64,
    pub addr: u64,
    pub len: u32,
    pub rw_flags: u32,
    pub user_data: u64,
    pub buf_index: u16,
    pub personality: u16,
    pub splice_fd_in: u32,
    pub pad2: [u64; 2usize],
}

pub struct IoUringFd(OwnedFd);

pub fn io_uring_setup(entries: u32, params: &mut io_uring_params) -> io::Result<IoUringFd> {
    // SAFETY: `params` is a valid, mutable pointer to an initialized
    // `io_uring_params` that is live for the duration of the syscall.
    // The kernel may write to this struct but will not retain the pointer
    // after returning.
    let result = unsafe { io_uring_setup_raw(entries, params as *mut _) };
    match result {
        // SAFETY: According to the io_uring_setup(2) syscall contract, on success
        // a fresh file descriptor is returned. No other code owns this FD yet,
        // and it must be closed by the caller.
        Ok(fd) => Ok(IoUringFd(unsafe { OwnedFd::from_raw_fd(fd) })),
        Err(err) => Err(io::Error::from_raw_os_error(err)),
    }
}

pub fn io_uring_enter(
    fd: &IoUringFd,
    to_submit: u32,
    min_complete: u32,
    flags: u32,
) -> io::Result<i32> {
    // SAFETY: fd is ensured to be a valid io_uring fd because of its type.
    let result = unsafe {
        io_uring_enter_raw(
            fd.0.as_raw_fd(),
            to_submit,
            min_complete,
            flags,
            std::ptr::null(),
        )
    };

    result.map_err(|err| io::Error::from_raw_os_error(err))
}
pub fn mmap_ring_single_mmap(
    fd: &IoUringFd,
    p: &io_uring_params,
) -> io::Result<UnsafeCell<MmapMut>> {
    assert!(p.features & IORING_FEAT_SINGLE_MMAP != 0);
    let sring_end = p.sq_off.array as usize + p.sq_entries as usize * size_of::<u32>();
    let cring_end = p.cq_off.cqes as usize + p.cq_entries as usize * size_of::<io_uring_cqe>();
    let mmap_size = usize::max(sring_end, cring_end);

    // SAFETY:
    // IORING_FEAT_SINGLE_MMAP guarantees that the SQ and CQ rings share a single
    // mmap starting at IORING_OFF_SQ_RING. The maximum accessed offset is the end
    // of either the SQ array or CQE array as described by the kernel-provided
    // offsets and entry counts, so mapping max(sring_end, cring_end) bytes is
    // sufficient and bounds all kernel and userspace accesses.
    Ok(UnsafeCell::new(unsafe {
        MmapOptions::new()
            .len(mmap_size)
            .populate()
            .offset(IORING_OFF_SQ_RING)
            .map_mut(fd.0.as_raw_fd())?
    }))
}

pub fn mmap_sqes_single_mmap(
    ring: &IoUringFd,
    p: &io_uring_params,
) -> io::Result<UnsafeCell<MmapMut>> {
    let sqe_entries = p.sq_entries as usize * size_of::<IOUringSqe>();

    // SAFETY:
    // The io_uring ABI defines the region at IORING_OFF_SQES as a contiguous array
    // of `sq_entries` `IOUringSqe`s with no extra metadata, so mapping
    // `sq_entries * sizeof(io_uring_sqe)` bytes fully covers all kernel and
    // userspace accesses to the SQE array.
    Ok(UnsafeCell::new(unsafe {
        MmapOptions::new()
            .len(sqe_entries)
            .populate()
            .offset(IORING_OFF_SQES)
            .map_mut(ring.0.as_raw_fd())?
    }))
}
