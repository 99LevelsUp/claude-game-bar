//! Windows helpers shared by the modules that hold kernel handles.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

/// A kernel handle, closed when dropped.
pub(crate) struct OwnedHandle(pub(crate) HANDLE);

// SAFETY: a kernel handle is a process-wide value; nothing here is tied to the creating thread.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        unsafe { CloseHandle(self.0) };
    }
}
