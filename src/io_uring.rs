use std::{
    cell::UnsafeCell,
    io::{self, ErrorKind},
    os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};

use memmap2::{MmapMut, MmapOptions};
use zerocopy::{FromZeros, IntoBytes};

use crate::sys::{
    IOUringSqe,
    bindings::{
        IORING_ENTER_GETEVENTS, IORING_FEAT_SINGLE_MMAP, IORING_OFF_SQ_RING, IORING_OFF_SQES,
        io_uring_cqe, io_uring_params, io_uring_sqe,
    },
    io_uring_enter_raw, io_uring_setup_raw,
};

pub fn io_uring_setup(entries: u32, params: &mut io_uring_params) -> io::Result<IoUringFd> {
    // SAFETY: `params` is a valid, mutable pointer to an initialized
    // `io_uring_params` that is live for the duration of the syscall.
    // The kernel may write to this struct but will not retain the pointer
    // after returning. No aliasing mutable references exist during the call.
    let result = unsafe { io_uring_setup_raw(entries, params as *mut _) };
    match result {
        // SAFETY: According to the io_uring_setup(2) syscall contract, on success
        // a fresh file descriptor is returned. No other code owns this FD yet,
        // and it must be closed by the caller, making it safe to wrap in OwnedFd.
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
    // SAFETY: `params` is a valid, mutable pointer to an initialized
    // `io_uring_params` that is live for the duration of the syscall.
    // The kernel may write to this struct but will not retain the pointer
    // after returning. No aliasing mutable references exist during the call.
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

type SRingElement = u32;
const QUEUE_DEPTH: u32 = 20;

pub struct IoUringFd(OwnedFd);
impl IoUringFd {
    pub fn new(fd: OwnedFd) -> Self {
        Self(fd)
    }
}

pub struct IoUring {
    fd: IoUringFd,
    params: io_uring_params,
    ring: UnsafeCell<MmapMut>,
    sqes: UnsafeCell<MmapMut>,
}

impl IoUring {
    pub fn new() -> io::Result<Self> {
        let mut params = io_uring_params::new_zeroed();
        let fd = io_uring_setup(QUEUE_DEPTH, &mut params)?;
        let ring = mmap_ring_single_mmap(&fd, &params)?;
        let sqes = mmap_sqes_single_mmap(&fd, &params)?;
        println!("{:#?}", params);
        let s = Self {
            params,
            fd,
            ring,
            sqes,
        };

        Ok(s)
    }

    #[inline(always)]
    fn mmap_base(&self) -> *const u8 {
        // SAFETY: `self.ring` is an UnsafeCell wrapping the mmap; valid for lifetime of &self
        unsafe { (*self.ring.get()).as_ptr() }
    }

    #[inline(always)]
    fn atomic_u32_at(&self, offset: u32) -> &AtomicU32 {
        let offset = offset as usize;
        let len = unsafe { &*self.ring.get() }.len();
        if offset + size_of::<AtomicU32>() > len {
            panic!("Invalid offset");
        }

        // SAFETY: offset points to valid u32 within the mmap, possibly concurrently modified by kernel
        unsafe { &*(self.mmap_base().add(offset) as *const AtomicU32) }
    }

    #[inline(always)]
    unsafe fn u32_at(&self, offset: u32) -> &u32 {
        let offset = offset as usize;
        let len = unsafe { &*self.ring.get() }.len();
        if offset + 4 > len {
            panic!("Invalid offset");
        }

        // SAFETY: offset points to a valid u32 in mmap, assumed immutable
        unsafe { &*(self.mmap_base().add(offset) as *const u32) }
    }

    pub fn sq_head_acquire(&self) -> u32 {
        self.atomic_u32_at(self.params.sq_off.head)
            .load(Ordering::Acquire)
    }

    pub fn sq_tail_relaxed(&self) -> u32 {
        // Single-threaded read of tail; no other writers
        self.atomic_u32_at(self.params.sq_off.tail)
            .load(Ordering::Relaxed)
    }

    pub fn publish_sq_tail(&self, new_tail: u32) {
        // Userspace writes; kernel reads. Store with Release.
        self.atomic_u32_at(self.params.sq_off.tail)
            .store(new_tail, Ordering::Release)
    }

    pub fn sq_ring_mask(&self) -> u32 {
        // Immutable kernel metadata, safe to read directly
        unsafe { *self.u32_at(self.params.sq_off.ring_mask) }
    }

    pub fn sq_ring_entries(&self) -> u32 {
        // Immutable kernel metadata, safe to read directly
        unsafe { *self.u32_at(self.params.sq_off.ring_entries) }
    }

    pub fn cq_ring_mask(&self) -> u32 {
        // Immutable kernel metadata, safe to read directly
        unsafe { *self.u32_at(self.params.cq_off.ring_mask) }
    }

    pub fn cq_ring_entries(&self) -> u32 {
        // Immutable kernel metadata, safe to read directly
        unsafe { *self.u32_at(self.params.cq_off.ring_entries) }
    }

    // CQ

    pub fn cq_head_acquire(&self) -> u32 {
        // Single-threaded user write assumed
        self.atomic_u32_at(self.params.cq_off.head)
            .load(Ordering::Acquire)
    }

    pub fn cq_tail_acquire(&self) -> u32 {
        self.atomic_u32_at(self.params.cq_off.tail)
            .load(Ordering::Acquire)
    }

    pub fn publish_cq_head(&self, new_head: u32) {
        self.atomic_u32_at(self.params.cq_off.head)
            .store(new_head, Ordering::Release)
    }

    pub fn submit_sqe(&self, sqe: IOUringSqe) -> io::Result<i32> {
        let head = self.sq_head_acquire();
        let tail = self.sq_tail_relaxed();

        let ring_index = tail & self.sq_ring_mask();

        if tail == head + self.sq_ring_entries() {
            panic!("Too many entries");
        }

        let sqe_index = tail % self.params.sq_entries;

        assert_eq!(
            ring_index, sqe_index,
            "Assumeing these are the same size like the example does"
        );

        // TODO: handle submission of too many entries

        // SAFETY: entry is in a valid position according to the tail
        unsafe {
            let sqe_pointer = self.sqe_ptr(sqe_index);
            (*sqe_pointer) = sqe;
        }

        // SAFETY: entry is in a valid position according to the tail and
        // points to a valid entry in the table
        unsafe {
            let ring_entry = self.sq_ring_element(ring_index);
            *ring_entry = ring_index;
        }

        self.publish_sq_tail(tail + 1);

        io_uring_enter(&self.fd, 1, 1, IORING_ENTER_GETEVENTS)
    }

    pub fn read_cqe(&self) -> Option<io_uring_cqe> {
        let tail = self.cq_tail_acquire();
        let head = self.cq_head_acquire();
        if head == tail {
            return None;
        }
        let idx = head & self.cq_ring_mask();
        let cqe = unsafe { *self.cqe_ptr(idx) };

        self.publish_cq_head(head + 1);
        return Some(cqe);
    }

    fn sqe_ptr(&self, idx: u32) -> *mut IOUringSqe {
        if idx >= self.params.sq_entries {
            panic!("Invalid index");
        }

        // SAFTEY: we don't access the mmap data, only the address
        unsafe {
            let base = (*self.sqes.get()).as_mut_ptr() as *mut IOUringSqe;
            base.add(idx as usize)
        }
    }

    fn cqe_ptr(&self, idx: u32) -> *mut io_uring_cqe {
        if idx >= self.params.cq_entries {
            panic!("Invalid index");
        }

        // SAFTEY: we don't access the mmap data, only the address
        unsafe {
            let base = (*self.ring.get())
                .as_mut_ptr()
                .add(self.params.cq_off.cqes as usize) as *mut io_uring_cqe;
            base.add(idx as usize)
        }
    }

    fn sq_ring_element(&self, idx: u32) -> *mut u32 {
        if idx >= self.sq_ring_entries() {
            panic!("Invalid index");
        }

        // SAFTEY: we don't access the mmap data, only the address
        unsafe {
            let array = (*self.ring.get())
                .as_mut_ptr()
                .add(self.params.sq_off.array as usize) as *mut u32;

            array.add(idx as usize)
        }
    }
}

pub fn mmap_ring_single_mmap(
    fd: &IoUringFd,
    p: &io_uring_params,
) -> io::Result<UnsafeCell<MmapMut>> {
    assert!(p.features & IORING_FEAT_SINGLE_MMAP != 0);
    let sring_end = p.sq_off.array as usize + p.sq_entries as usize * size_of::<SRingElement>();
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
