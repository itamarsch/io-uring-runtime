//! Raw Linux io_uring bindings.
//!
//! This module exposes the Linux kernel ABI directly.
//! All functions are unsafe.
//! No Rust aliasing or lifetime guarantees apply.
//! The kernel may mutate shared memory at any time.

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(dead_code)]

use core::ffi::c_void;

use crate::sys::bindings::io_uring_params;

unsafe fn errno() -> i32 {
    unsafe { *libc::__errno_location() }
}

/// # Safety
/// - `params` must be a valid, non-null pointer to an `io_uring_params` struct that can be mutated by the kernel.
/// - The caller must ensure that `entries` is within the valid range for io_uring ring size.
pub unsafe fn io_uring_setup_raw(entries: u32, params: *mut io_uring_params) -> Result<i32, i32> {
    let ret = unsafe { libc::syscall(libc::SYS_io_uring_setup, entries, params) };
    if ret == -1 {
        Err(unsafe { errno() })
    } else {
        Ok(ret as i32)
    }
}

/// # Safety
/// - `fd` must be a valid io_uring file descriptor obtained from `io_uring_setup`.
/// - `sig` must be null or a valid pointer to a `sigset_t` structure.
/// - The caller must ensure that the syscall parameters are valid according to the Linux io_uring_enter documentation.
pub unsafe fn io_uring_enter_raw(
    fd: i32,
    to_submit: u32,
    min_complete: u32,
    flags: u32,
    sig: *const c_void,
) -> Result<i32, i32> {
    let ret = unsafe {
        libc::syscall(
            libc::SYS_io_uring_enter,
            fd,
            to_submit,
            min_complete,
            flags,
            sig,
        )
    };
    if ret == -1 {
        Err(unsafe { errno() })
    } else {
        Ok(ret as i32)
    }
}

/// # Safety
/// - `fd` must be a valid io_uring file descriptor obtained from `io_uring_setup`.
/// - `arg` must be a valid pointer depending on the `opcode`, or null if not required.
/// - `nr_args` must match the expected number of arguments for the given `opcode`.
/// - The caller must ensure that the registration operation is valid according to the io_uring documentation.
pub unsafe fn io_uring_register_raw(
    fd: i32,
    opcode: u32,
    arg: *const c_void,
    nr_args: u32,
) -> Result<i32, i32> {
    let ret = unsafe { libc::syscall(libc::SYS_io_uring_register, fd, opcode, arg, nr_args) };
    if ret == -1 {
        Err(unsafe { errno() })
    } else {
        Ok(ret as i32)
    }
}
