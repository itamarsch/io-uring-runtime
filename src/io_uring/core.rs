use std::{
    cell::UnsafeCell,
    io::{self},
    sync::atomic::{AtomicU32, Ordering},
};

use memmap2::MmapMut;
use zerocopy::FromZeros;

use crate::sys::{
    IOUringSqe, IoUringFd,
    bindings::{
        IORING_ENTER_SQ_WAKEUP, IORING_SETUP_SQPOLL, IORING_SQ_NEED_WAKEUP, io_uring_cqe,
        io_uring_params,
    },
    io_uring_enter, io_uring_setup, mmap_ring_single_mmap, mmap_sqes_single_mmap,
};

const QUEUE_DEPTH: u32 = 1 << 15;
pub(super) struct IoUringCore {
    fd: IoUringFd,
    params: io_uring_params,
    ring: UnsafeCell<MmapMut>,
    sqes: UnsafeCell<MmapMut>,
    reserve_tail: AtomicU32,
    commit_tail: AtomicU32,
}

// // SAFTEY:
// // - the ring buffers and sqe buffers are managed very carfully
// //   and all operations that access them, are ensuring the access is managed.
// unsafe impl Sync for IoUringCore {}

impl IoUringCore {
    pub fn new() -> io::Result<Self> {
        let mut params = io_uring_params::new_zeroed();
        params.flags |= IORING_SETUP_SQPOLL;

        let fd = io_uring_setup(QUEUE_DEPTH, &mut params)?;
        let ring = mmap_ring_single_mmap(&fd, &params)?;
        let sqes = mmap_sqes_single_mmap(&fd, &params)?;
        let s = Self {
            params,
            fd,
            ring,
            sqes,
            reserve_tail: AtomicU32::new(0),
            commit_tail: AtomicU32::new(0),
        };
        assert_eq!(
            params.sq_entries,
            s.sq_ring_entries(),
            "Implementation assumes this, uses "
        );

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

    fn sq_head_acquire(&self) -> u32 {
        self.atomic_u32_at(self.params.sq_off.head)
            .load(Ordering::Acquire)
    }

    fn sq_tail_relaxed(&self) -> u32 {
        // Single-threaded read of tail; no other writers
        self.atomic_u32_at(self.params.sq_off.tail)
            .load(Ordering::Relaxed)
    }

    fn publish_sq_tail(&self, new_tail: u32) {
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

    // No need for this, params.cq_entries
    // pub fn cq_ring_entries(&self) -> u32 {
    //     // Immutable kernel metadata, safe to read directly
    //     unsafe { *self.u32_at(self.params.cq_off.ring_entries) }
    // }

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

    pub fn sq_flags_relaxed(&self) -> u32 {
        self.atomic_u32_at(self.params.sq_off.flags)
            .load(Ordering::Relaxed)
    }

    pub fn reserve_sqe(&self, sqe: IOUringSqe) {
        // There are a couple of invariant here:

        // the kernel makes sure this is true in its implementation
        // sq.head <= sq.tail

        // We need to make sure of this when we submit entries so that we don't overwrite our own entries
        // sq.tail < sq.head + sq.entries

        // Every submission goes through a reservation
        // sq.tail <= self.commsion_tail <= self.reserve_tail < sq.head + sq.entries

        // Another invariant that holds out throughout the application is that:
        // Every sqe has a unique id of its own (that current reserve_tail)

        // This allocates the id for this sqe, and ensures:
        // self.reserve_tail < sq.head + sq.entries
        let reserve_tail = self.reserve_tail.fetch_add(1, Ordering::Relaxed);
        loop {
            let head = self.sq_head_acquire();
            if reserve_tail + 1 - head > self.sq_ring_entries() {
                core::hint::spin_loop();
            } else {
                break;
            }
        }

        // This index is completly ours! We can modify the sqe!
        let index = reserve_tail & self.sq_ring_mask();

        // The following code, assuemes the ring array and the entry array are the same size,
        // The io_uring api returns sizes for each one of these, but we assert they are equal on creation

        // SAFETY:
        // - reserved_tail is updated atomically so this call has a unique reserved_tail
        // - we spin looped in order to check that the queue has enough space for us
        // - these array are completley synchronized in their sizes and values, we treat them as one
        unsafe {
            let sqe_pointer = self.sqe_ptr(index);
            *sqe_pointer = sqe;

            let ring_entry = self.sq_ring_element(index);
            *ring_entry = index;
        }

        loop {
            let commit_tail = self.commit_tail.load(Ordering::Acquire);
            if commit_tail == reserve_tail {
                // The commit tail points to a tail that is ensured to have
                self.commit_tail.store(reserve_tail + 1, Ordering::Release);
                break;
            }
            // We might have started the reservation in the middle of another reservation
            // Wait for all previous reservation to commit so that we can commit ourselves
            core::hint::spin_loop();
        }
    }

    // SAFETY / INVARIANT:
    // Only a single thread may publish sq.tail.
    // All SQE producers must commit entries in order via commit_tail, reserve_sqe ensures this
    pub unsafe fn publish_sqes(&self) {
        loop {
            let commit_tail = self.commit_tail.load(Ordering::Acquire);
            let published = self.sq_tail_relaxed();

            if commit_tail != published {
                break;
            }
            core::hint::spin_loop();
        }
        let commit_tail = self.commit_tail.load(Ordering::Acquire);
        self.publish_sq_tail(commit_tail);
    }

    pub fn wakeup_if_needed(&self) -> io::Result<()> {
        let flags = self.sq_flags_relaxed();
        if flags & IORING_SQ_NEED_WAKEUP != 0 {
            _ = io_uring_enter(&self.fd, 0, 0, IORING_ENTER_SQ_WAKEUP)?;
        }
        Ok(())
    }

    // SAFETY / INVARIANT:
    // This function assumes a single CQ consumer.
    // Concurrent calls would race on cq.head.
    pub unsafe fn read_cqes(&self) -> Vec<io_uring_cqe> {
        // We know for sure that head <= tail
        loop {
            let tail = self.cq_tail_acquire();
            let head = self.cq_head_acquire();
            if tail != head {
                break;
            }
            core::hint::spin_loop();
        }

        let tail = self.cq_tail_acquire();
        let head = self.cq_head_acquire();

        let cqes = (head..tail)
            .map(|i| {
                let idx = i & self.cq_ring_mask();
                unsafe { *self.cqe_ptr(idx) }
            })
            .collect();

        self.publish_cq_head(tail);
        return cqes;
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
