// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the guard reads from Windows: the conditions that end a takeover, the
//! processes it watches, and the few events it sends itself.

use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, RECT, WAIT_TIMEOUT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, SM_REMOTESESSION};

use crate::rules::{EndReason, Held};

/// A virtual key no keyboard has, for the self-check.
const PROBE_VK: u16 = 0xE8;
/// The unicode "key" of typed text, which has nothing to release.
const VK_PACKET: u16 = 0xE7;

pub(super) fn set_dpi_aware() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Holds the computer-wide name for as long as this process lives.
pub(super) fn claim_computer() -> Result<(), EndReason> {
    let name: Vec<u16> = "Global\\AgentMuxDesktopTakeover".encode_utf16().chain([0]).collect();
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    // Refused access means another user's guard holds it.
    if mutex.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err(EndReason::AlreadyTaken);
    }
    Ok(())
}

pub(super) struct Watched(Vec<HANDLE>);

impl Watched {
    pub(super) fn open(pids: &[u32]) -> Result<Self, EndReason> {
        pids.iter()
            .map(|&pid| {
                let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
                (!h.is_null()).then_some(h).ok_or(EndReason::AgentMuxGone)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }

    pub(super) fn gone(&self) -> Option<EndReason> {
        self.0.iter().any(|&h| unsafe { WaitForSingleObject(h, 0) } != WAIT_TIMEOUT).then_some(EndReason::AgentMuxGone)
    }
}

/// The computer as it was at the start.
pub(super) struct Computer {
    monitors: Vec<[i32; 4]>,
    remote: bool,
    integrity: u32,
}

impl Computer {
    pub(super) fn read() -> Result<Self, ()> {
        let integrity = integrity(unsafe { GetCurrentProcess() }).ok_or(())?;
        let monitors = monitors();
        if monitors.is_empty() {
            return Err(());
        }
        Ok(Self { monitors, remote: remote_session(), integrity })
    }

    /// Why a takeover can't go on right now, if it can't.
    pub(super) fn wrong_now(&self) -> Option<EndReason> {
        if secure_desktop() {
            Some(EndReason::SecureDesktop)
        } else if remote_session() != self.remote {
            Some(EndReason::SessionChanged)
        } else if monitors() != self.monitors {
            Some(EndReason::MonitorsChanged)
        } else if self.elevated_in_front() {
            Some(EndReason::ElevatedWindow)
        } else {
            None
        }
    }

    /// A window the hooks may not see input for (UIPI): Esc isn't certain there.
    fn elevated_in_front(&self) -> bool {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 {
            return false;
        }
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return true;
        }
        // A process whose level can't be read is taken to be above this one.
        let above = integrity(process).is_none_or(|level| level > self.integrity);
        unsafe { CloseHandle(process) };
        above
    }
}

pub(super) fn monitors() -> Vec<[i32; 4]> {
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, rect: *mut RECT, out: LPARAM) -> i32 {
        let (rect, out) = unsafe { (&*rect, &mut *(out as *mut Vec<[i32; 4]>)) };
        out.push([rect.left, rect.top, rect.right, rect.bottom]);
        1
    }
    let mut out: Vec<[i32; 4]> = Vec::new();
    unsafe { EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(each), &mut out as *mut _ as LPARAM) };
    out.sort_unstable();
    out
}

fn remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

/// UAC, the sign-in screen and the lock screen are other desktops.
fn secure_desktop() -> bool {
    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if desktop.is_null() {
        return true;
    }
    let mut name = [0u16; 64];
    let ok = unsafe {
        GetUserObjectInformationW(desktop, UOI_NAME, name.as_mut_ptr().cast(), size_of::<[u16; 64]>() as u32, null_mut())
    };
    unsafe { CloseDesktop(desktop) };
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    ok == 0 || !String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case("Default")
}

/// The process's integrity level: medium, high and so on.
fn integrity(process: HANDLE) -> Option<u32> {
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    // u64 for the alignment TOKEN_MANDATORY_LABEL needs.
    let mut buf = [0u64; 16];
    let mut len = 0u32;
    let ok = unsafe {
        GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr().cast(), size_of::<[u64; 16]>() as u32, &mut len)
    };
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return None;
    }
    let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid };
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    (count > 0).then(|| unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
}

/// A key or mouse button is down.
pub(super) fn anything_held() -> bool {
    (1..=0xFEi32).any(|vk| unsafe { GetAsyncKeyState(vk) } < 0)
}

fn keyboard(vk: u16, flags: u32, extra: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: extra as usize } },
    }
}

fn mouse(data: u32, flags: u32, extra: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: extra as usize } },
    }
}

fn send(inputs: &[INPUT]) {
    if !inputs.is_empty() {
        unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    }
}

/// One event for each hook, which each swallows. The move is one pixel because Windows drops
/// a move of nothing before any hook sees it.
pub(super) fn send_probe(probe: u32) {
    let mut step = mouse(0, MOUSEEVENTF_MOVE, probe);
    step.Anonymous.mi.dx = 1;
    send(&[keyboard(PROBE_VK, KEYEVENTF_KEYUP, probe), step]);
}

/// Let go of what the agent holds, so nothing stays stuck down. Unmarked: a mark would be
/// dropped as the agent's leftover input.
pub(super) fn release(held: &[Held]) {
    let ups: Vec<INPUT> = held
        .iter()
        .filter_map(|h| match *h {
            Held::Key(VK_PACKET) => None,
            Held::Key(vk) => Some(keyboard(vk, KEYEVENTF_KEYUP, 0)),
            Held::Button(0) => Some(mouse(0, MOUSEEVENTF_LEFTUP, 0)),
            Held::Button(1) => Some(mouse(0, MOUSEEVENTF_RIGHTUP, 0)),
            Held::Button(2) => Some(mouse(0, MOUSEEVENTF_MIDDLEUP, 0)),
            Held::Button(x) => Some(mouse(u32::from(x - 2), MOUSEEVENTF_XUP, 0)),
        })
        .collect();
    send(&ups);
}
