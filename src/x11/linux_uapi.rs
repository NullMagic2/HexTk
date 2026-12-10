//! Module: hex_toolkit.x11.linux_uapi
//! Purpose: Transfer one borrowed descriptor with an actual Unix socket byte prefix.
//! Created: 2026-10-06
//! Architecture: Private Linux x86-64 socket ABI boundary; the safe X11 owner
//! retains framing, partial-write history and native resource qualification.
//! No native implementation is bundled. C-runtime replacement remains deferred.
//! References: https://man7.org/linux/man-pages/man2/sendmsg.2.html
//! https://man7.org/linux/man-pages/man3/cmsg.3.html

#![allow(unsafe_code)]

use std::io;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
use std::ffi::{c_int, c_void};
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
use std::os::fd::AsRawFd;

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
const SOCKET_LEVEL: c_int = 1;
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
const DESCRIPTOR_RIGHTS: c_int = 1;
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
const SEND_NO_SIGNAL: c_int = 0x4000;

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
#[repr(C)]
struct IoVector {
    base: *mut c_void,
    length: usize,
}

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
#[repr(C)]
struct MessageHeader {
    name: *mut c_void,
    name_length: u32,
    name_padding: u32,
    vectors: *mut IoVector,
    vector_count: usize,
    control: *mut c_void,
    control_length: usize,
    flags: c_int,
    flags_padding: u32,
}

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
#[repr(C)]
struct ControlHeader {
    length: usize,
    level: c_int,
    kind: c_int,
}

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
#[repr(C)]
struct DescriptorControl {
    header: ControlHeader,
    descriptor: c_int,
    padding: c_int,
}

#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
unsafe extern "C" {
    fn sendmsg(socket: c_int, message: *const MessageHeader, flags: c_int) -> isize;
}

// These records describe only Linux x86-64: native word-aligned CMSG_LEN/SPACE
// are the header plus the descriptor, and that same range rounded to a word.
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
const DESCRIPTOR_CONTROL_LENGTH: usize =
    std::mem::size_of::<ControlHeader>() + std::mem::size_of::<c_int>();
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
const DESCRIPTOR_CONTROL_SPACE: usize =
    DESCRIPTOR_CONTROL_LENGTH.next_multiple_of(std::mem::size_of::<usize>());

/// Send rights with one nonempty byte prefix; a positive result is never retried with ancillary
/// rights. Neither success nor the count qualifies server import or display.
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
pub(crate) fn send_fd(
    stream: &UnixStream,
    bytes: &[u8],
    descriptor: BorrowedFd<'_>,
) -> io::Result<usize> {
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty descriptor message",
        ));
    }
    let mut vector = IoVector {
        base: bytes.as_ptr().cast_mut().cast(),
        length: bytes.len(),
    };
    let mut control = DescriptorControl {
        header: ControlHeader {
            length: DESCRIPTOR_CONTROL_LENGTH,
            level: SOCKET_LEVEL,
            kind: DESCRIPTOR_RIGHTS,
        },
        descriptor: descriptor.as_raw_fd(),
        padding: 0,
    };
    let message = MessageHeader {
        name: std::ptr::null_mut(),
        name_length: 0,
        name_padding: 0,
        vectors: &mut vector,
        vector_count: 1,
        control: (&mut control as *mut DescriptorControl).cast(),
        control_length: DESCRIPTOR_CONTROL_SPACE,
        flags: 0,
        flags_padding: 0,
    };
    loop {
        // SAFETY: The ABI records and control payload outlive this synchronous call;
        // the socket stays valid. sendmsg only reads the bytes and retains no pointers.
        let sent = unsafe { sendmsg(stream.as_raw_fd(), &message, SEND_NO_SIGNAL) };
        if sent < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        let sent = sent as usize;
        if sent > bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "descriptor write exceeded input",
            ));
        }
        return Ok(sent);
    }
}

#[cfg(not(all(target_arch = "x86_64", target_pointer_width = "64")))]
pub(crate) fn send_fd(
    _stream: &UnixStream,
    _bytes: &[u8],
    _descriptor: BorrowedFd<'_>,
) -> io::Result<usize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "X11 descriptor transfer requires Linux x86-64",
    ))
}
