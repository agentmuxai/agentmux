// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Windows handle that is closed when it goes out of scope.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

pub struct Owned(pub HANDLE);

impl Owned {
    /// Whether `h` is a real handle (the calls differ in whether they say failure with null or with -1).
    pub fn valid(h: HANDLE) -> Option<Owned> {
        (!h.is_null() && h != INVALID_HANDLE_VALUE).then_some(Owned(h))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this program and is closed once, here.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: a handle is a number the kernel resolves; one thread owns each `Owned`.
unsafe impl Send for Owned {}
