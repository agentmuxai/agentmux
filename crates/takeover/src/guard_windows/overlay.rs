// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One click-through window per monitor: the red band along the edges while the
//! agent has control, and the indicator at the top right. Nothing moves in it.

use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush, GetDC, GetTextExtentPoint32W, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DEFAULT_CHARSET, DIB_RGB_COLORS, HDC, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, RegisterClassW, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, MSG, PBT_APMSUSPEND, PM_NOREMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_ENDSESSION, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use super::{now, system, Msg};
use crate::rules::EndReason;

const PING: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const HIDE: u32 = WM_APP + 3;

static EVENTS: OnceLock<Sender<Msg>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shows {
    /// The countdown's seconds.
    Countdown(u64),
    /// Waiting for every key to be let go.
    LetGo,
    Control,
}

impl Shows {
    fn code(self) -> usize {
        match self {
            Self::Control => 0,
            Self::LetGo => 1,
            Self::Countdown(secs) => 1 + secs as usize,
        }
    }

    fn from_code(code: usize) -> Self {
        match code {
            0 => Self::Control,
            1 => Self::LetGo,
            n => Self::Countdown(n as u64 - 1),
        }
    }

    /// The title, and what goes before and after the Esc key.
    fn words(self, agent: &str) -> (String, &'static str) {
        match self {
            Self::Countdown(secs) => (format!("{agent} TAKES CONTROL IN {secs}"), "to cancel"),
            Self::LetGo => ("LET GO OF EVERY KEY".to_string(), "to cancel"),
            Self::Control => (format!("{agent} HAS CONTROL"), "to take back"),
        }
    }
}

pub(super) struct Overlay {
    thread: u32,
    seen: Arc<AtomicU64>,
}

impl Overlay {
    pub(super) fn start(agent: &str, events: Sender<Msg>) -> Result<Self, ()> {
        let _ = EVENTS.set(events);
        let agent: String = agent.chars().filter(|c| !c.is_control()).take(24).collect::<String>().to_uppercase();
        let seen = Arc::new(AtomicU64::new(now()));
        let answered = seen.clone();
        let (ready, wait) = mpsc::channel();
        std::thread::spawn(move || run(&agent, &answered, &ready));
        let thread = wait.recv_timeout(Duration::from_secs(3)).map_err(|_| ())??;
        seen.store(now(), Ordering::Relaxed);
        Ok(Self { thread, seen })
    }

    pub(super) fn seen(&self) -> u64 {
        self.seen.load(Ordering::Relaxed)
    }

    pub(super) fn ping(&self) {
        unsafe { PostThreadMessageW(self.thread, PING, 0, 0) };
    }

    /// Take the band and the indicator away.
    pub(super) fn hide(&self) {
        unsafe { PostThreadMessageW(self.thread, HIDE, 0, 0) };
    }

    pub(super) fn show(&self, shows: Shows) {
        unsafe { PostThreadMessageW(self.thread, SHOW, shows.code(), 0) };
    }
}

struct Window {
    hwnd: HWND,
    rect: [i32; 4],
}

fn run(agent: &str, answered: &AtomicU64, ready: &Sender<Result<u32, ()>>) {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE) };
    let Some(windows) = create() else {
        let _ = ready.send(Err(()));
        return;
    };
    let first = Shows::Countdown(3);
    if !windows.iter().all(|w| paint(w, agent, first)) {
        let _ = ready.send(Err(()));
        return;
    }
    for w in &windows {
        unsafe { ShowWindow(w.hwnd, SW_SHOWNOACTIVATE) };
    }
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut pings = 0u32;
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        match msg.message {
            PING => {
                answered.store(now(), Ordering::Relaxed);
                pings = pings.wrapping_add(1);
                // Another topmost window may have covered the overlay.
                if pings % 10 == 0 {
                    for w in &windows {
                        unsafe { SetWindowPos(w.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
                    }
                }
            }
            HIDE => {
                for w in &windows {
                    unsafe { ShowWindow(w.hwnd, SW_HIDE) };
                }
            }
            SHOW => {
                let shows = Shows::from_code(msg.wParam);
                // A band that can't be drawn ends it: never control without a band.
                if !windows.iter().all(|w| paint(w, agent, shows)) {
                    super::note(format_args!("the band or the indicator could not be drawn"));
                    happened(EndReason::CannotBlock);
                }
                answered.store(now(), Ordering::Relaxed);
            }
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
}

fn happened(reason: EndReason) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(Msg::Happened(reason));
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_WTSSESSION_CHANGE => match wparam as u32 {
            WTS_SESSION_LOCK => happened(EndReason::Locked),
            WTS_SESSION_UNLOCK => {}
            // Console and remote connect and disconnect, logon and logoff.
            _ => happened(EndReason::SessionChanged),
        },
        WM_POWERBROADCAST if wparam as u32 == PBT_APMSUSPEND => happened(EndReason::Sleep),
        WM_ENDSESSION if wparam != 0 => happened(EndReason::SessionChanged),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create() -> Option<Vec<Window>> {
    let class: Vec<u16> = "AgentMuxTakeover".encode_utf16().chain([0]).collect();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let mut wc: WNDCLASSW = unsafe { std::mem::zeroed() };
    wc.lpfnWndProc = Some(window_proc);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    if unsafe { RegisterClassW(&wc) } == 0 {
        return None;
    }
    let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    let windows: Vec<Window> = system::monitors()
        .into_iter()
        .map(|rect| {
            let [left, top, right, bottom] = rect;
            let hwnd = unsafe {
                CreateWindowExW(
                    style,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_POPUP,
                    left,
                    top,
                    right - left,
                    bottom - top,
                    null_mut(),
                    null_mut(),
                    instance,
                    std::ptr::null(),
                )
            };
            (!hwnd.is_null()).then_some(Window { hwnd, rect })
        })
        .collect::<Option<_>>()?;
    let first = windows.first()?;
    (unsafe { WTSRegisterSessionNotification(first.hwnd, NOTIFY_FOR_THIS_SESSION) } != 0).then_some(windows)
}

/// A monitor's picture: premultiplied BGRA rows, top down.
struct Picture<'a> {
    pixels: &'a mut [u32],
    w: i32,
    h: i32,
}

impl Picture<'_> {
    fn set(&mut self, x: i32, y: i32, argb: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.pixels[(y * self.w + x) as usize] = argb;
        }
    }

    fn fill(&mut self, [left, top, right, bottom]: [i32; 4], argb: u32) {
        for y in top..bottom {
            for x in left..right {
                self.set(x, y, argb);
            }
        }
    }

    /// The soft red band: solid at the edge, fading inward.
    fn band(&mut self, solid: i32, fade: i32) {
        let red = |alpha: f32| {
            let a = (alpha * 255.0) as u32;
            (a << 24) | ((230 * a / 255) << 16) | ((40 * a / 255) << 8) | (40 * a / 255)
        };
        let at: Vec<u32> = (0..fade)
            .map(|d| {
                if d < solid {
                    red(0.62)
                } else {
                    let left = 1.0 - (d - solid) as f32 / (fade - solid) as f32;
                    red(0.42 * left * left)
                }
            })
            .collect();
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            let dy = y.min(h - 1 - y);
            // Only the sides of a middle row are in the band.
            let spans = if dy < fade { [(0, w), (0, 0)] } else { [(0, fade.min(w)), ((w - fade).max(0), w)] };
            for (from, to) in spans {
                for x in from..to {
                    let d = x.min(w - 1 - x).min(dy);
                    if let Some(&c) = at.get(d.max(0) as usize) {
                        self.set(x, y, c);
                    }
                }
            }
        }
    }
}

fn font(dc: HDC, height: i32, weight: i32) -> *mut core::ffi::c_void {
    let face: Vec<u16> = "Segoe UI".encode_utf16().chain([0]).collect();
    let font = unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            0,
            0,
            u32::from(ANTIALIASED_QUALITY),
            0,
            face.as_ptr(),
        )
    };
    unsafe { SelectObject(dc, font) };
    font
}

fn measure(dc: HDC, text: &[u16]) -> i32 {
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size) };
    size.cx
}

/// White on solid red, top right: the title, then "[Esc] to take back".
fn indicator(dc: HDC, picture: &mut Picture, agent: &str, shows: Shows) {
    let s = (picture.h as f32 / 1080.0).clamp(0.75, 2.0);
    let px = |v: f32| (v * s) as i32;
    let (title, after) = shows.words(agent);
    let title: Vec<u16> = title.encode_utf16().collect();
    let after: Vec<u16> = after.encode_utf16().collect();
    let esc: Vec<u16> = "Esc".encode_utf16().collect();

    let big = font(dc, px(60.0), 800);
    let title_w = measure(dc, &title);
    let key_font = font(dc, px(40.0), 800);
    let esc_w = measure(dc, &esc);
    let small = font(dc, px(46.0), 600);
    let after_w = measure(dc, &after);
    let (key_w, gap) = (esc_w + px(32.0), px(16.0));
    let second_w = key_w + gap + after_w;

    let (pad_x, pad_y, margin) = (px(38.0), px(18.0), px(28.0));
    let box_w = title_w.max(second_w) + 2 * pad_x;
    let box_h = px(72.0) + px(60.0) + 2 * pad_y;
    let right = picture.w - margin;
    let rect = [right - box_w, margin, right, margin + box_h];
    picture.fill(rect, 0x00C4_161C);
    // The Esc key: a white outline.
    let key_left = right - pad_x - second_w;
    let key_top = margin + pad_y + px(72.0) + px(4.0);
    let key = [key_left, key_top, key_left + key_w, key_top + px(54.0)];
    picture.fill(key, 0x00FF_FFFF);
    let line = px(4.0).max(2);
    picture.fill([key[0] + line, key[1] + line, key[2] - line, key[3] - line], 0x00C4_161C);

    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        SelectObject(dc, big);
        TextOutW(dc, right - pad_x - title_w, margin + pad_y, title.as_ptr(), title.len() as i32);
        SelectObject(dc, key_font);
        TextOutW(dc, key_left + px(16.0), key_top + px(1.0), esc.as_ptr(), esc.len() as i32);
        SelectObject(dc, small);
        TextOutW(dc, key_left + key_w + gap, key_top - px(5.0), after.as_ptr(), after.len() as i32);
        GdiFlush();
    }
    // GDI leaves alpha at zero: the whole box is opaque, with rounded corners.
    let radius = px(14.0);
    for y in rect[1]..rect[3] {
        for x in rect[0]..rect[2] {
            if x < 0 || y < 0 || x >= picture.w || y >= picture.h {
                continue;
            }
            let dx = (rect[0] + radius - x).max(x - (rect[2] - 1 - radius)).max(0);
            let dy = (rect[1] + radius - y).max(y - (rect[3] - 1 - radius)).max(0);
            let i = (y * picture.w + x) as usize;
            picture.pixels[i] = if dx * dx + dy * dy > radius * radius { 0 } else { picture.pixels[i] | 0xFF00_0000 };
        }
    }
    // Deselected by the caller's DeleteDC; the fonts go now.
    for f in [big, key_font, small] {
        unsafe { DeleteObject(f) };
    }
}

fn paint(window: &Window, agent: &str, shows: Shows) -> bool {
    let [left, top, right, bottom] = window.rect;
    let (w, h) = (right - left, bottom - top);
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..info.bmiHeader
    };
    let screen = unsafe { GetDC(null_mut()) };
    let dc = unsafe { CreateCompatibleDC(screen) };
    let mut bits = null_mut();
    let bitmap = unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    let mut ok = false;
    if !bitmap.is_null() && !bits.is_null() {
        let old = unsafe { SelectObject(dc, bitmap) };
        // The DIB section holds w*h 32-bit pixels, zeroed, for as long as `bitmap`.
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize) };
        let mut picture = Picture { pixels, w, h };
        if shows == Shows::Control {
            picture.band((h / 108).max(6), (h / 12).max(48));
        }
        indicator(dc, &mut picture, agent, shows);
        let at = POINT { x: left, y: top };
        let size = SIZE { cx: w, cy: h };
        let from = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        ok = unsafe { UpdateLayeredWindow(window.hwnd, screen, &at, &size, dc, &from, 0, &blend, ULW_ALPHA) } != 0;
        unsafe { SelectObject(dc, old) };
    }
    unsafe {
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
    }
    ok
}
