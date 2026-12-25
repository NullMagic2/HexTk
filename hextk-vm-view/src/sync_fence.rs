//! Module: hextk_vm_view.sync_fence
//! Purpose: Explicit GPU sync fence wrapper supporting Linux sync_file and drm-syncobj timelines.
//! Created: 2026-12-25
//! Architecture: Wraps OwnedFd sync fences with non-blocking and bounded poll readiness waits
//! so DMA-BUF scanout frames avoid tearing across AMD, Intel, and NVIDIA drivers.

#![deny(unsafe_code)]

use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

/// Discriminant for explicit synchronization primitives attached to a DMA-BUF scanout frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncFenceKind {
    SyncFile,
    DrmSyncobjTimeline { timeline_point: u64 },
}

/// Shareable explicit GPU synchronization fence backed by a Linux file descriptor.
#[derive(Clone, Debug)]
pub struct ExplicitSyncFence {
    fd: Arc<OwnedFd>,
    kind: SyncFenceKind,
}

impl ExplicitSyncFence {
    pub fn from_sync_file(fd: OwnedFd) -> Self {
        Self {
            fd: Arc::new(fd),
            kind: SyncFenceKind::SyncFile,
        }
    }

    pub fn from_drm_syncobj(fd: OwnedFd, timeline_point: u64) -> Self {
        Self {
            fd: Arc::new(fd),
            kind: SyncFenceKind::DrmSyncobjTimeline { timeline_point },
        }
    }

    pub fn from_shared_fd(fd: Arc<OwnedFd>, kind: SyncFenceKind) -> Self {
        Self { fd, kind }
    }

    pub const fn kind(&self) -> SyncFenceKind {
        self.kind
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    pub fn shared_fd(&self) -> Arc<OwnedFd> {
        self.fd.clone()
    }

    pub fn try_clone_fd(&self) -> ToolkitResult<OwnedFd> {
        self.fd.try_clone().map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Render,
                ErrorKind::Io,
                format!("sync fence: dup fd: {e}"),
            )
        })
    }

    /// Waits up to timeout for the fence FD to become readable (signaled).
    pub fn wait(&self, timeout: Duration) -> ToolkitResult<bool> {
        #[cfg(target_os = "linux")]
        {
            let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            linux_poll::poll_fd_readable(self.fd.as_ref(), ms)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = timeout;
            Ok(true)
        }
    }

    pub fn is_signaled(&self) -> ToolkitResult<bool> {
        self.wait(Duration::ZERO)
    }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux_poll {
    use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
    use std::ffi::c_int;
    use std::os::fd::{AsRawFd, OwnedFd};

    const POLLIN: i16 = 0x0001;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
    }

    pub(super) fn poll_fd_readable(fd: &OwnedFd, timeout_ms: i32) -> ToolkitResult<bool> {
        let mut pfd = PollFd {
            fd: fd.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        };
        let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
        if rc >= 0 {
            return Ok(rc > 0 && (pfd.revents & POLLIN) != 0);
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        Err(ToolkitError::message(
            ErrorDomain::Render,
            ErrorKind::Io,
            format!("sync fence: poll: {err}"),
        ))
    }
}
