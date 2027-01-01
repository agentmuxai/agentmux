// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The low-level keyboard and mouse hooks, on a thread that does nothing else.
//! Windows drops a hook that answers too slowly, so the callbacks only ask
//! [`Blocker`](crate::rules::Blocker).

use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, HC_ACTION,
    KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER, WM_XBUTTONDOWN,
    WM_XBUTTONUP,
};

use super::{blocker, die, now, Msg};
use crate::rules::{Input, Step, Verdict};

const PING: u32 = WM_APP + 1;
const BACKSTOP: u32 = WM_APP + 2;
/// How long the main thread has to end the process after input is given back.
const BACKSTOP_MS: u32 = 4_000;

static STEPS: OnceLock<Sender<Msg>> = OnceLock::new();

pub(super) struct Hooks {
    thread: u32,
    seen: Arc<AtomicU64>,
}

impl Hooks {
    pub(super) fn start(steps: Sender<Msg>) -> Result<Self, ()> {
        let _ = STEPS.set(steps);
        let seen = Arc::new(AtomicU64::new(now()));
        let answered = seen.clone();
        let (ready, wait) = mpsc::channel();
        std::thread::spawn(move || run(&answered, &ready));
        let thread = wait.recv_timeout(Duration::from_secs(2)).map_err(|_| ())??;
        seen.store(now(), Ordering::Relaxed);
        Ok(Self { thread, seen })
    }

    /// When the hook thread last answered a ping.
    pub(super) fn seen(&self) -> u64 {
        self.seen.load(Ordering::Relaxed)
    }

    pub(super) fn ping(&self) {
        unsafe { PostThreadMessageW(self.thread, PING, 0, 0) };
    }
}

fn run(answered: &AtomicU64, ready: &Sender<Result<u32, ()>>) {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // The queue exists before anyone posts to this thread.
    unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
    let module = unsafe { GetModuleHandleW(std::ptr::null()) };
    let keyboard = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) };
    let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) };
    if keyboard.is_null() || mouse.is_null() {
        let _ = ready.send(Err(()));
        return;
    }
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        match msg.message {
            PING => answered.store(now(), Ordering::Relaxed),
            BACKSTOP => {
                unsafe { SetTimer(null_mut(), 0, BACKSTOP_MS, None) };
            }
            WM_TIMER if msg.hwnd.is_null() => die(),
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
    die();
}

/// Ask the rules; true when the event is to be swallowed.
fn dispatch(input: Input) -> bool {
    let (verdict, step) = match blocker().as_mut() {
        Some(b) => b.on(input, now()),
        None => (Verdict::Pass, None),
    };
    if let Some(step) = step {
        if matches!(step, Step::Finished(_)) {
            unsafe { PostThreadMessageW(GetCurrentThreadId(), BACKSTOP, 0, 0) };
        }
        if let Some(tx) = STEPS.get() {
            let _ = tx.send(Msg::Step(step));
        }
    }
    verdict == Verdict::Swallow
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if dispatch(Input::Key { vk: k.vkCode as u16, down, extra: k.dwExtraInfo }) {
            return 1;
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let extra = m.dwExtraInfo;
        // XBUTTON1 and XBUTTON2 arrive in the high word of mouseData.
        let x = 2 + (m.mouseData >> 16) as u8;
        let button = |button, down| Input::Button { button, down, extra };
        let input = match wparam as u32 {
            WM_LBUTTONDOWN => button(0, true),
            WM_LBUTTONUP => button(0, false),
            WM_RBUTTONDOWN => button(1, true),
            WM_RBUTTONUP => button(1, false),
            WM_MBUTTONDOWN => button(2, true),
            WM_MBUTTONUP => button(2, false),
            WM_XBUTTONDOWN => button(x, true),
            WM_XBUTTONUP => button(x, false),
            _ => Input::Motion { extra },
        };
        if dispatch(input) {
            return 1;
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}
