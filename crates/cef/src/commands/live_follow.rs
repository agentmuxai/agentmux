// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The picture that follows the cursor while a window tab is dragged out of its strip
// (docs/reports/REPORT_LIVE_TEAROFF_CHROME_STYLE_2026_11_04.md §5, "preview-follow"). The drag is the
// untouched HTML5/OLE drag and nothing is torn off until release: a click-through, window-sized picture
// of the source window is moved by the mouse hook while a release would tear the tab off, and on release
// the real window opens at its last place (`landing`). The picture has its own thread and message loop
// so the hook only calls `SetWindowPos` with `SWP_ASYNCWINDOWPOS` (Windows removes a slow hook). It
// never touches the window pool, so a cancelled drag leaves nothing to restore.
//
// A pane's picture is also the pane in hand while it is dragged over its own layout. There it takes the
// shape of the rect the armed drop would give the pane (`resize`), and, once the pane stands in that rect on
// screen, its picture is taken again there (`capture`): a pane laid out for the rect, where the first
// picture resized to another shape is a squashed one (the operator, 2026-11-12: "we have the shape but not
// the aspect ratio"). The pixels themselves are live_follow_picture.rs.

use std::sync::Arc;

use crate::state::AppState;

/// Where the picture's top-left goes for a cursor at `cursor`: the window is held at a fixed offset from
/// the cursor, the one the real tear-off would use, so the cursor stays on the tab that was grabbed.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn follow_origin(cursor: (i32, i32), offset: (i32, i32)) -> (i32, i32) {
    (cursor.0 - offset.0, cursor.1 - offset.1)
}

/// The picture's top-left for a cursor, with the whole picture kept inside `area` (a monitor's work area:
/// left, top, width, height): at its offset from the cursor until an edge of the area stops it, as a window
/// stops at the edge of the screen. The cursor itself goes on.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn place_within(cursor: (i32, i32), offset: (i32, i32), size: (i32, i32), area: (i32, i32, i32, i32)) -> (i32, i32) {
    let (ox, oy) = follow_origin(cursor, offset);
    let (x, y, _, _) =
        crate::commands::window_pool::clamp_rect_within(ox, oy, size.0, size.1, area.0, area.1, area.2, area.3);
    (x, y)
}

/// Whether the picture is shown for a cursor at `cursor` (screen pixels). A window tab's shows below the tear
/// line (the strip's bottom edge plus the tear threshold) or out of its window above or beside it (`past`:
/// `past_edges`), where a release tears it off (the same rule `decideTabRelease` uses), and not over another
/// AgentMux window, where a release merges the tab. A pane has no tear line: its picture is the
/// dragged pane itself, at the pane's own size, and it shows wherever the cursor is except over `quiet`, the
/// body of the layout the drag began in (left, top, right, bottom). There the layout already shows the pane
/// where it would land, so the hand holds nothing and the cursor alone says a drag is on (the operator,
/// 2026-11-13: "it does not need to show at all while a user is hovering over the main window tab body ...
/// when going off window or into another tab, thats when we want to see its original shape").
#[cfg(any(target_os = "windows", test))]
pub(crate) fn picture_wanted(
    cursor: (i32, i32),
    tear_line_y: Option<i32>,
    over_other_window: bool,
    quiet: Option<(i32, i32, i32, i32)>,
    past: Option<(i32, i32, i32)>,
) -> bool {
    match tear_line_y {
        Some(line) => {
            let out = past.is_some_and(|(left, top, right)| cursor.0 < left || cursor.1 < top || cursor.0 >= right);
            (cursor.1 > line || out) && !over_other_window
        }
        None => !quiet.is_some_and(|(l, t, r, b)| cursor.0 >= l && cursor.0 < r && cursor.1 >= t && cursor.1 < b),
    }
}

#[cfg(target_os = "windows")]
pub use win::{begin, capture, end, fade, landing, on_cursor, on_escape, on_session_end, picture_held, picture_shown, quiet, resize};

#[cfg(not(target_os = "windows"))]
pub fn begin(_state: &Arc<AppState>, _args: &serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(serde_json::Value::Null)
}

#[cfg(not(target_os = "windows"))]
pub fn end() -> Result<serde_json::Value, String> {
    Ok(serde_json::Value::Null)
}

#[cfg(not(target_os = "windows"))]
pub fn resize(_args: &serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(serde_json::Value::Null)
}

#[cfg(not(target_os = "windows"))]
pub fn quiet(_args: &serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(serde_json::Value::Null)
}

#[cfg(not(target_os = "windows"))]
pub fn fade(_args: &serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(serde_json::Value::Null)
}

#[cfg(not(target_os = "windows"))]
pub async fn capture(_state: &Arc<AppState>, _args: &serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({ "staged": false }))
}

/// The picture's commands by name: `live_follow_begin`, `live_follow_resize`, `live_follow_capture`,
/// `live_follow_quiet`, `live_follow_fade`, `capture_pane_picture` and `cut_pane_picture` (the pane cut out of the window's
/// picture for the tear-off, pane_picture.rs), and `live_follow_end` for any other.
pub async fn route(cmd: &str, state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    match cmd {
        "live_follow_begin" => begin_blocking(state, args).await,
        "live_follow_resize" => resize_blocking(args).await,
        "live_follow_capture" => capture(state, args).await,
        "capture_pane_picture" => super::pane_picture::capture(state, args).await,
        "cut_pane_picture" => super::pane_picture::cut(args).await,
        "debug_native_window_picture" => super::native_picture::measure(state, args).await,
        "live_follow_quiet" => quiet(args),
        "live_follow_fade" => fade(args),
        _ => end(),
    }
}

/// `begin` on the blocking pool: it decodes the picture and waits for the picture's thread to be ready.
pub async fn begin_blocking(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let (state, args) = (state.clone(), args.clone());
    tokio::task::spawn_blocking(move || begin(&state, &args))
        .await
        .map_err(|e| format!("live_follow_begin join error: {}", e))?
}

/// `resize` on the blocking pool: it composes the picture at its new size, a few megabytes at most.
pub async fn resize_blocking(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let args = args.clone();
    tokio::task::spawn_blocking(move || resize(&args))
        .await
        .map_err(|e| format!("live_follow_resize join error: {}", e))?
}

/// The alpha (0 to 255) of a picture shown at `opacity` (0 to 1). Never under `MIN_ALPHA`: a picture the page
/// asked to fade is still a picture, and one that cannot be seen would read as the drag having dropped it.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn alpha_of(opacity: f64) -> u8 {
    const MIN_ALPHA: f64 = 26.0;
    if opacity.is_nan() {
        return 255;
    }
    (opacity * 255.0).round().clamp(MIN_ALPHA, 255.0) as u8
}

/// The next alpha of a fade from `shown` to `target`: one step of `FADE_STEP` toward it, never past it.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn fade_step(shown: u8, target: u8) -> u8 {
    const FADE_STEP: u8 = 24;
    if shown < target {
        shown.saturating_add(FADE_STEP).min(target)
    } else {
        shown.saturating_sub(FADE_STEP).max(target)
    }
}

/// The source window's edges a window tab has to be carried past, above and beside, to be out of it (left, top,
/// right, screen pixels): a margin of `margin_dip` around its client area.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn past_edges(client_origin: (i32, i32), client_width: i32, margin_dip: f64, scale: f64) -> (i32, i32, i32) {
    let margin = (margin_dip * scale).round() as i32;
    (client_origin.0 - margin, client_origin.1 - margin, client_origin.0 + client_width + margin)
}

/// Where the cursor holds a picture of `size`, made from one of `source_size` that was pressed at `grab`: the
/// same spot of the pane, so the grab scales with the picture, and is kept inside it. Always from the original
/// grab, never from a previous size's offset, so the pane's own size has the original alignment back.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn offset_within(grab: (i32, i32), source_size: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    let scaled = |g: i32, from: i32, to: i32| {
        let at = if from > 0 && from != to { (g as i64 * to as i64 / from as i64) as i32 } else { g };
        at.min(to - 1).max(0)
    };
    (scaled(grab.0, source_size.0, size.0), scaled(grab.1, source_size.1, size.1))
}

#[cfg(target_os = "windows")]
mod win {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::sync::{Arc, Mutex};

    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW, PostMessageW,
        PostQuitMessage,
        KillTimer, RegisterClassExW, SetTimer, SetWindowPos, TranslateMessage, UpdateLayeredWindow, HWND_TOP, MSG, SWP_ASYNCWINDOWPOS,
        SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, ULW_ALPHA, WM_APP,
        WM_ERASEBKGND, WM_DESTROY, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use crate::commands::live_follow_picture::{compose, crop_bgra, crop_rect, Landed, LandedPictures, Wash};
    use crate::commands::tear_monitors::{desktop, sized, under, Area, Landing, Screen};
    use crate::state::AppState;

    const CLASS_NAME: &str = "AgentMuxLiveFollow";
    /// Sent to the picture's window: destroy it now.
    const WM_FOLLOW_END: u32 = WM_APP + 0x61;
    /// Sent to the picture's window when the drag is over: destroy it shortly, if nobody has asked sooner.
    const WM_FOLLOW_GRACE: u32 = WM_APP + 0x62;
    /// Sent to the picture's window: paint the picture waiting in `PENDING_REPAINT`, at its size.
    const WM_FOLLOW_RESIZE: u32 = WM_APP + 0x63;
    /// Sent to the picture's window: fade to the opacity in `TARGET_ALPHA`.
    const WM_FOLLOW_FADE: u32 = WM_APP + 0x64;
    /// Sent to the picture's window: the pointer reached a monitor of another scale, paint at the follower's size.
    const WM_FOLLOW_RESCALE: u32 = WM_APP + 0x65;
    const TIMER_ID: usize = 1;
    /// The timer of a fade: a step of `fade_step` every `FADE_TICK_MS`, about 120 ms from solid to faded.
    const FADE_TIMER_ID: usize = 2;
    const FADE_TICK_MS: u32 = 15;
    /// The longest a picture lives if nothing ends it (a drag that never reports its end).
    const FAILSAFE_MS: u32 = 120_000;
    /// How long a picture stays after the drag ends: the real window is promoted at its place meanwhile.
    const GRACE_MS: u32 = 1_500;
    /// The JPEG quality a pane's window is pictured at for `capture`.
    const CAPTURE_QUALITY: u8 = 80;

    struct Follower {
        hwnd: usize,
        /// The source window's label: a pane's picture is taken again of it (`capture`).
        label: String,
        size: (i32, i32),
        /// Cursor to the window's top-left, physical pixels: `grab` scaled to the current size (`offset_within`).
        offset: (i32, i32),
        /// The grab the pane was pressed with, physical pixels, kept as is across resizes.
        grab: (i32, i32),
        /// DIP to the physical pixels of the monitor the picture is sized for: the one under the pointer.
        scale: f64,
        /// The size wanted now, DIP: the pane's own, or the landing rect's (`resize`).
        size_dip: (f64, f64),
        /// The monitors as they were when the drag began.
        screens: Vec<Screen>,
        /// Where the picture stops: around all of them (`tear_monitors::desktop`). Fixed for the drag.
        desktop: Option<Area>,
        /// A change of scale is being painted: that paint places the picture, a move does not.
        rescaling: bool,
        /// The picture as first shown, BGRA at `source_size`: another size is resized from it (`compose`).
        source: Arc<Vec<u8>>,
        source_size: (i32, i32),
        /// Screen y below which a window tab's picture is shown; a pane has none and shows everywhere.
        tear_line_y: Option<i32>,
        /// The source window's edges a window tab's picture also shows past, above and beside (`past_edges`).
        past: Option<(i32, i32, i32)>,
        /// The body of the layout a pane's drag began in, screen pixels (left, top, right, bottom): the picture
        /// is not shown over it (`picture_wanted`). None for a window tab, and for a pane whose page gave none.
        quiet: Option<(i32, i32, i32, i32)>,
        /// Whether `quiet` holds now: the page turns it off while the window shows another window tab, whose
        /// layout shows nothing of the pane (`quiet`).
        quiet_on: bool,
        /// Where the hook last saw the cursor, screen pixels: a new size is placed around it (`resize`).
        cursor: Option<(i32, i32)>,
        shown: bool,
        /// Where the picture was last put (clamped to the desktop).
        last: (i32, i32),
        /// `landing` has handed `last` to a promote.
        landed: bool,
        /// The landing rect whose own picture is on show, or none while it is the first picture resized.
        shows: Option<String>,
        /// The pictures taken of the pane in its landing rects (`capture`): one is staged until the page says
        /// the pane stood still for it (`resize` with `adopt`), then kept for the drag.
        pictures: LandedPictures,
    }

    static FOLLOWER: Mutex<Option<Follower>> = Mutex::new(None);
    /// Whether the picture is on screen, readable without the lock the hook thread holds on every move.
    static PICTURE_SHOWN: AtomicBool = AtomicBool::new(false);
    /// Whether a pane's picture is held out of sight over its own layout at times (`quiet`): the drag then
    /// shows no picture there at all, not the shell's either (`picture_held`).
    static PICTURE_HELD: AtomicBool = AtomicBool::new(false);
    /// The opacity the page asked for (`fade`), as an alpha. It is the page's to set and outlives a picture: a
    /// drop guide can show before the picture of its drag is made. Solid again when a drag ends.
    static TARGET_ALPHA: AtomicU8 = AtomicU8::new(255);
    /// The alpha the picture is painted with now: on its way to `TARGET_ALPHA` during a fade.
    static SHOWN_ALPHA: AtomicU8 = AtomicU8::new(255);
    /// The picture `resize` composed, for the window's thread to paint (`WM_FOLLOW_RESIZE`); a newer one
    /// replaces an unpainted one, and the end of the picture clears it.
    static PENDING_REPAINT: Mutex<Option<Repaint>> = Mutex::new(None);

    struct Repaint {
        bgra: Arc<Vec<u8>>,
        size: (i32, i32),
        /// Where the picture goes at this size, when it is on screen: put there in the same call that paints
        /// it, so it never shows at its new size in its old place.
        at: Option<(i32, i32)>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn num(args: &serde_json::Value, key: &str) -> Result<f64, String> {
        args.get(key).and_then(|v| v.as_f64()).ok_or_else(|| format!("missing {}", key))
    }

    /// The picture as BGRA at `w` x `h` (scaled if the capture is another size), opaque.
    fn decode_bgra(jpeg: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
        let decoded = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| format!("picture does not decode: {}", e))?
            .into_rgba8();
        let rgba = if decoded.width() == w && decoded.height() == h {
            decoded
        } else {
            image::imageops::resize(&decoded, w, h, image::imageops::FilterType::Triangle)
        };
        let mut bgra = rgba.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok(bgra)
    }

    /// Put the picture of the source window under the cursor's drag. `args`: `sourceWindowLabel`, `picture`
    /// (base64 JPEG), `windowWidth` and `windowHeight` (the window's outer size, DIP), `offsetX` and `offsetY`
    /// (cursor to the window's top-left, DIP), `tearLineY` (the strip's bottom plus the tear threshold,
    /// viewport DIP) and `tearMargin` (one tab's height, DIP). A window tab's picture stays hidden until the cursor
    /// passes the tear line or leaves the window by the margin above or beside; a pane's (no
    /// `tearLineY`) shows at the cursor's next move.
    pub fn begin(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        use base64::Engine;
        let label = args
            .get("sourceWindowLabel")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing sourceWindowLabel".to_string())?;
        let picture = args.get("picture").and_then(|v| v.as_str()).ok_or_else(|| "missing picture".to_string())?;
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(picture)
            .map_err(|e| format!("picture is not base64: {}", e))?;
        let source = unsafe { crate::commands::window::resolve_window_hwnd_strict(state, label) }
            .ok_or_else(|| format!("no window for {}", label))?;
        let (scale, client_left, client_top, client_width) = unsafe {
            let dpi = GetDpiForWindow(source);
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(source, &mut origin);
            let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(source, &mut client);
            (if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }, origin.x, origin.y, client.right - client.left)
        };
        let px = |dip: f64| (dip * scale).round() as i32;
        let size_dip = (num(args, "windowWidth")?, num(args, "windowHeight")?);
        let size = sized(size_dip, scale);
        let offset = (px(num(args, "offsetX")?), px(num(args, "offsetY")?));
        let tear_line_y = args.get("tearLineY").and_then(|v| v.as_f64()).map(|line| client_top + px(line));
        let past = args
            .get("tearMargin")
            .and_then(|v| v.as_f64())
            .filter(|_| tear_line_y.is_some())
            .map(|margin| super::past_edges((client_left, client_top), client_width, margin, scale));
        let screens = crate::app::all_screens();
        let quiet = if tear_line_y.is_none() { quiet_area(args, (client_left, client_top), client_width)? } else { None };
        let bgra = Arc::new(decode_bgra(&jpeg, size.0 as u32, size.1 as u32)?);

        end_now();
        // A new picture starts at the opacity asked for, with no fade to it.
        SHOWN_ALPHA.store(TARGET_ALPHA.load(Ordering::Acquire), Ordering::Release);
        let hwnd = spawn_overlay(bgra.clone(), size)?;
        *FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())? = Some(Follower {
            hwnd,
            label: label.to_string(),
            size,
            offset: super::offset_within(offset, size, size),
            grab: offset,
            scale,
            size_dip,
            desktop: desktop(&screens),
            screens,
            rescaling: false,
            source: bgra,
            source_size: size,
            tear_line_y,
            past,
            quiet,
            quiet_on: true,
            cursor: None,
            shown: false,
            last: (0, 0),
            landed: false,
            shows: None,
            pictures: LandedPictures::default(),
        });
        PICTURE_HELD.store(quiet.is_some(), Ordering::Release);
        tracing::info!(
            target: "dnd:tearoff",
            label = %label, width = size.0, height = size.1, tear_line_y = ?tear_line_y, quiet = ?quiet,
            "[live-follow] picture ready; it shows with the cursor's next move"
        );
        // The drag ended while the picture was being made: nothing will move it, so it goes.
        if !crate::commands::tear_off_hook::hook_session_active() {
            on_session_end();
        }
        Ok(serde_json::Value::Null)
    }

    /// Drop the picture now (the page's drag is over and its real window is up, or the drag was cancelled).
    pub fn end() -> Result<serde_json::Value, String> {
        end_now();
        TARGET_ALPHA.store(255, Ordering::Release);
        Ok(serde_json::Value::Null)
    }

    fn end_now() {
        let taken = FOLLOWER.lock().ok().and_then(|mut g| g.take());
        PICTURE_SHOWN.store(false, Ordering::Release);
        PICTURE_HELD.store(false, Ordering::Release);
        if let Ok(mut pending) = PENDING_REPAINT.lock() {
            *pending = None;
        }
        if let Some(f) = taken {
            unsafe { PostMessageW(f.hwnd as HWND, WM_FOLLOW_END, 0, 0) };
        }
    }

    /// The size the page asks for (`windowWidth`, `windowHeight`), DIP.
    fn asked_size(args: &serde_json::Value) -> Result<(f64, f64), String> {
        Ok((num(args, "windowWidth")?, num(args, "windowHeight")?))
    }

    /// Give the picture another size (`windowWidth`, `windowHeight`, DIP): the shape of the rect the drop
    /// would give the pane while one is armed (`landingKey` names the rect), or the pane's own size again
    /// (pane-live-follow.ts). With a picture kept for that rect (`capture`; `adopt` keeps the one just
    /// taken), it is that picture: the pane as it is laid out there. Without one, the first picture is
    /// resized to the size, squashed where the shape differs, until the rect's own is taken. The cursor keeps
    /// its place on the pane: the picture takes its new size around the cursor, where it last was. A drop
    /// arms while the pointer rests, so no move would bring a picture that changed size around its own corner
    /// back under the pointer. Composed outside the follower's lock, which the hook thread takes on every move.
    pub fn resize(args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let key = args.get("landingKey").and_then(|v| v.as_str());
        let adopt = args.get("adopt").and_then(|v| v.as_bool()).unwrap_or(false);
        let (hwnd, scale, size, kept, source, source_size) = {
            let mut guard = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?;
            let Some(f) = guard.as_mut() else { return Ok(serde_json::Value::Null) };
            f.size_dip = asked_size(args)?;
            let size = sized(f.size_dip, f.scale);
            if let Some(key) = key.filter(|_| adopt) {
                f.pictures.adopt(key);
            }
            let kept = key.and_then(|key| f.pictures.kept_for(key, size));
            let shows = kept.as_ref().and(key);
            if f.size == size && f.shows.as_deref() == shows {
                return Ok(serde_json::Value::Null);
            }
            (f.hwnd, f.scale, size, kept, f.source.clone(), f.source_size)
        };
        let shows = kept.as_ref().and(key).map(str::to_string);
        let bgra = kept.unwrap_or_else(|| Arc::new(compose(&source, source_size, size)));
        let mut guard = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?;
        // The picture ended, or another began, while this one was composed.
        // Or the pointer reached another scale meanwhile: that paint takes the size asked for (`rescale`).
        let Some(f) = guard.as_mut().filter(|f| f.hwnd == hwnd && f.scale == scale) else {
            return Ok(serde_json::Value::Null);
        };
        f.size = size;
        f.shows = shows;
        // This paint is at the current scale and places the picture: a rescale still queued may find another size
        // than it composed and leave it to this one, so the hand must move again.
        f.rescaling = false;
        f.offset = super::offset_within(f.grab, f.source_size, size);
        let at = if f.shown { f.cursor.map(|cursor| place(cursor, f.offset, size, f.desktop)) } else { None };
        if let Some(at) = at {
            f.last = at;
        }
        *PENDING_REPAINT.lock().map_err(|_| "repaint state poisoned".to_string())? = Some(Repaint { bgra, size, at });
        unsafe { PostMessageW(hwnd as HWND, WM_FOLLOW_RESIZE, 0, 0) };
        Ok(serde_json::Value::Null)
    }

    /// Hook thread, on every mouse move of a window-tab drag: show, move or hide the picture. Never
    /// blocks: a contended lock skips the move, and the window calls are asynchronous.
    pub fn on_cursor(x: i32, y: i32, over_other_window: bool) {
        let Ok(mut guard) = FOLLOWER.try_lock() else { return };
        let Some(f) = guard.as_mut() else { return };
        track(f, x, y, over_other_window);
    }

    /// The body of the layout a pane's drag began in, as the page gave it (`quiet`: `left`, `top`, `width`,
    /// `height` in CSS px of a viewport `viewportWidth` wide), in screen pixels (left, top, right, bottom). The
    /// page's px are scaled by the window's client width, as a picture of the window is (`capture`), so a
    /// zoomed page is read right. None when the page gave none.
    fn quiet_area(
        args: &serde_json::Value,
        client_origin: (i32, i32),
        client_width: i32,
    ) -> Result<Option<(i32, i32, i32, i32)>, String> {
        let Some(area) = args.get("quiet").filter(|q| !q.is_null()) else { return Ok(None) };
        let viewport_width = num(area, "viewportWidth")?;
        if !(viewport_width > 0.0) || client_width <= 0 {
            return Ok(None);
        }
        let ratio = client_width as f64 / viewport_width;
        let px = |css: f64| (css * ratio).round() as i32;
        let (left, top) = (client_origin.0 + px(num(area, "left")?), client_origin.1 + px(num(area, "top")?));
        Ok(Some((left, top, left + px(num(area, "width")?), top + px(num(area, "height")?))))
    }

    /// Turn the quiet area on or off (`on`): off while the window shows another window tab than the one the
    /// drag began in, where nothing on screen shows the pane; on again when it is back. The picture is shown or
    /// hidden for the cursor where it is, without waiting for its next move. A no-op with no picture.
    pub fn quiet(args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let on = args.get("on").and_then(|v| v.as_bool()).ok_or_else(|| "missing on".to_string())?;
        let mut guard = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?;
        let Some(f) = guard.as_mut() else { return Ok(serde_json::Value::Null) };
        f.quiet_on = on;
        if let Some((x, y)) = f.cursor {
            track(f, x, y, false);
        }
        Ok(serde_json::Value::Null)
    }

    /// Show the picture at `opacity` (0 to 1, 1 is solid): the page fades it while its layout shows drop guides,
    /// which are drawn in the page, under the picture (the operator, 2026-11-15: "when the follow pane is over
    /// the guide, can you make the follow pane 70% transparent?"). The picture fades to it over a few frames,
    /// where it is, shown or not. With no picture yet, the next one starts at it.
    pub fn fade(args: &serde_json::Value) -> Result<serde_json::Value, String> {
        TARGET_ALPHA.store(super::alpha_of(num(args, "opacity")?), Ordering::Release);
        let hwnd = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?.as_ref().map(|f| f.hwnd);
        if let Some(hwnd) = hwnd {
            unsafe { PostMessageW(hwnd as HWND, WM_FOLLOW_FADE, 0, 0) };
        }
        Ok(serde_json::Value::Null)
    }

    /// Show, move or hide the picture for a cursor at (x, y).
    fn track(f: &mut Follower, x: i32, y: i32, over_other_window: bool) {
        f.cursor = Some((x, y));
        let hwnd = f.hwnd as HWND;
        // The size follows the monitor under the pointer, so it changes once as the pointer crosses.
        if let Some(screen) = under(&f.screens, (x, y)).filter(|s| s.scale != f.scale) {
            f.scale = screen.scale;
            f.size = sized(f.size_dip, f.scale);
            f.offset = super::offset_within(f.grab, f.source_size, f.size);
            f.shows = None;
            f.rescaling = true;
            unsafe { PostMessageW(hwnd, WM_FOLLOW_RESCALE, 0, 0) };
        }
        let quiet = if f.quiet_on { f.quiet } else { None };
        if !super::picture_wanted((x, y), f.tear_line_y, over_other_window, quiet, f.past) {
            if f.shown {
                f.shown = false;
                PICTURE_SHOWN.store(false, Ordering::Release);
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                    );
                }
            }
            return;
        }
        let (px, py) = place((x, y), f.offset, f.size, f.desktop);
        f.last = (px, py);
        if f.shown && f.rescaling {
            return;
        }
        let (insert_after, flags) = if f.shown {
            (std::ptr::null_mut(), SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
        } else {
            (HWND_TOP, SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
        };
        f.shown = true;
        PICTURE_SHOWN.store(true, Ordering::Release);
        unsafe { SetWindowPos(hwnd, insert_after, px, py, 0, 0, flags) };
    }

    /// Where the picture goes for the cursor: at its offset, stopped only by the outer edges of the desktop, so it
    /// may lie across two monitors, as a window does.
    fn place(cursor: (i32, i32), offset: (i32, i32), size: (i32, i32), desktop: Option<Area>) -> (i32, i32) {
        match desktop {
            Some(area) => super::place_within(cursor, offset, size, area),
            None => super::follow_origin(cursor, offset),
        }
    }

    /// Picture thread: paint the picture at the size for the monitor now under the pointer, and put it in place in
    /// the same call, so the grabbed spot stays under the pointer. Composed outside the follower's lock.
    unsafe fn rescale(hwnd: HWND) {
        let taken = FOLLOWER.lock().ok().and_then(|g| {
            g.as_ref().filter(|f| f.hwnd == hwnd as usize).map(|f| (f.source.clone(), f.source_size, f.size))
        });
        let Some((source, source_size, size)) = taken else { return };
        let bgra = compose(&source, source_size, size);
        let at = {
            let Ok(mut guard) = FOLLOWER.lock() else { return };
            // Another crossing since (its own message composes), or a `resize` (its paint places the picture).
            let Some(f) = guard.as_mut().filter(|f| f.hwnd == hwnd as usize && f.size == size) else { return };
            f.rescaling = false;
            let at = f.cursor.filter(|_| f.shown).map(|cursor| place(cursor, f.offset, size, f.desktop));
            if let Some(at) = at {
                f.last = at;
            }
            at
        };
        if let Err(e) = paint(hwnd, &bgra, size, at) {
            tracing::warn!(target: "dnd:tearoff", error = %e, "[live-follow] the picture could not be rescaled");
        }
    }

    /// What `capture` takes its picture for, read from the page's request and the follower.
    struct CapturePlan {
        hwnd: usize,
        label: String,
        key: String,
        /// The size the hand shows the pane at for this rect, physical pixels.
        size: (i32, i32),
        /// The pane on screen: left, top, width, height, CSS px of the page.
        rect: (f64, f64, f64, f64),
        /// The page's viewport width, CSS px.
        viewport_width: f64,
        wash: Option<Wash>,
    }

    /// The plan for a request, or none when there is nothing to take: no picture is following, or the rect's
    /// picture is already kept.
    fn capture_plan(args: &serde_json::Value) -> Result<Option<CapturePlan>, String> {
        let key = args.get("landingKey").and_then(|v| v.as_str()).ok_or_else(|| "missing landingKey".to_string())?;
        let rect = args.get("rect").ok_or_else(|| "missing rect".to_string())?;
        let wash = match args.get("wash").filter(|w| !w.is_null()) {
            Some(w) => {
                let channel = |k: &str| num(w, k).map(|v| v.round().clamp(0.0, 255.0) as u8);
                Some(Wash { rgb: (channel("r")?, channel("g")?, channel("b")?), alpha: num(w, "a")? })
            }
            None => None,
        };
        let guard = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?;
        let Some(f) = guard.as_ref() else { return Ok(None) };
        let size = sized(asked_size(args)?, f.scale);
        if f.pictures.kept_for(key, size).is_some() {
            return Ok(None);
        }
        Ok(Some(CapturePlan {
            hwnd: f.hwnd,
            label: f.label.clone(),
            key: key.to_string(),
            size,
            rect: (num(rect, "left")?, num(rect, "top")?, num(rect, "width")?, num(rect, "height")?),
            viewport_width: num(args, "viewportWidth")?,
            wash,
        }))
    }

    /// Take the pane's picture again, as it stands in its landing rect now: `landingKey` (the rect's name),
    /// `rect` (the pane on screen, CSS px), `viewportWidth` (CSS px), `windowWidth` and `windowHeight` (the
    /// size the hand shows it at for this rect, DIP), and `wash` (`r`, `g`, `b`, `a`: the landing zone's fill
    /// over the pane, taken back out of the picture). The window's whole viewport is pictured, as for the
    /// first picture (a clipped capture flickers the window), and the pane is cut out of it here, so the page
    /// does none of the work. The picture is only staged: the page keeps it with its next `resize` (`adopt`)
    /// if the pane stood still while it was taken. Answers `{ staged }`.
    pub async fn capture(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let Some(plan) = capture_plan(args)? else { return Ok(serde_json::json!({ "staged": false })) };
        let started = std::time::Instant::now();
        let jpeg = crate::browser_api::routes::capture_window_viewport(state, &plan.label, CAPTURE_QUALITY).await?;
        let pictured_ms = started.elapsed().as_millis() as u64;
        let staged = tokio::task::spawn_blocking(move || stage(plan, &jpeg, pictured_ms, started))
            .await
            .map_err(|e| format!("live_follow_capture join error: {}", e))??;
        Ok(serde_json::json!({ "staged": staged }))
    }

    /// Cut the pane out of the window's picture, at the hand's size, and stage it on the follower it was
    /// taken for. False when that follower is gone.
    fn stage(plan: CapturePlan, jpeg_base64: &str, pictured_ms: u64, started: std::time::Instant) -> Result<bool, String> {
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(jpeg_base64)
            .map_err(|e| format!("picture is not base64: {}", e))?;
        let window = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| format!("picture does not decode: {}", e))?
            .into_rgb8();
        let crop = crop_rect(plan.rect, plan.viewport_width, (window.width(), window.height()))
            .ok_or_else(|| "the pane is not in the picture".to_string())?;
        let pane = crop_bgra(window.as_raw(), window.width(), crop, plan.wash)
            .ok_or_else(|| "the pane is not in the picture".to_string())?;
        let bgra = Arc::new(compose(&pane, (crop.2 as i32, crop.3 as i32), plan.size));
        let mut guard = FOLLOWER.lock().map_err(|_| "follower state poisoned".to_string())?;
        let Some(f) = guard.as_mut().filter(|f| f.hwnd == plan.hwnd) else { return Ok(false) };
        tracing::info!(
            target: "dnd:tearoff",
            key = %plan.key, width = plan.size.0, height = plan.size.1, pictured_ms,
            total_ms = started.elapsed().as_millis() as u64,
            "[live-follow] the pane was pictured in its landing rect"
        );
        f.pictures.stage(Landed { key: plan.key, bgra, size: plan.size });
        Ok(true)
    }

    /// Whether the window picture is on screen now. Asked from the drag's own thread on every cursor move, while
    /// the hook thread holds the follower's lock on every move too, so it reads a flag instead: a contended lock
    /// would answer no and bring the shell's picture back for a frame.
    pub fn picture_shown() -> bool {
        PICTURE_SHOWN.load(Ordering::Acquire)
    }

    /// Whether a pane's picture exists that is held out of sight over its own layout: the shell's picture must
    /// not stand in for it there. Read from the drag's own thread on every cursor move, so a flag, as above.
    pub fn picture_held() -> bool {
        PICTURE_HELD.load(Ordering::Acquire)
    }

    /// Where the real window should open: the picture's last place and the monitor under the pointer, if the
    /// picture is on screen. Handed out once, so a later tear-off can't reuse it.
    pub fn landing() -> Option<Landing> {
        let mut guard = FOLLOWER.lock().ok()?;
        let f = guard.as_mut().filter(|f| f.shown && !f.landed)?;
        let pointer = f.cursor?;
        f.landed = true;
        Some(Landing { at: f.last, pointer, screen: under(&f.screens, pointer) })
    }

    /// Escape: the tear-off is cancelled, so the picture goes at once.
    pub fn on_escape() {
        end_now();
        TARGET_ALPHA.store(255, Ordering::Release);
    }

    /// The drag's hook session is over (release, Escape, or stopped). A hidden picture goes now; a shown one
    /// stays for its grace time, under the window about to be promoted at its place.
    pub fn on_session_end() {
        // The drag is over, and its guides with it: the next drag's picture is solid until the page says otherwise.
        TARGET_ALPHA.store(255, Ordering::Release);
        let state = FOLLOWER.lock().ok().and_then(|g| g.as_ref().map(|f| (f.hwnd, f.shown)));
        match state {
            Some((hwnd, true)) => {
                unsafe { PostMessageW(hwnd as HWND, WM_FOLLOW_GRACE, 0, 0) };
            }
            Some((_, false)) => end_now(),
            None => {}
        }
    }

    fn spawn_overlay(bgra: Arc<Vec<u8>>, size: (i32, i32)) -> Result<usize, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Result<usize, String>>();
        std::thread::Builder::new()
            .name("live-follow".to_string())
            .spawn(move || unsafe {
                let hwnd = match create_overlay(&bgra, size) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                drop(bgra);
                let _ = tx.send(Ok(hwnd as usize));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if let Ok(mut g) = FOLLOWER.lock() {
                    if g.as_ref().is_some_and(|f| f.hwnd == hwnd as usize) {
                        *g = None;
                        PICTURE_SHOWN.store(false, Ordering::Release);
                    }
                }
            })
            .map_err(|e| format!("failed to spawn the picture thread: {}", e))?;
        rx.recv().map_err(|e| format!("picture thread ended early: {}", e))?
    }

    /// A hidden, click-through, never-activated popup holding the picture. Click-through (layered and
    /// transparent) keeps it out of hit-testing, so the OS drag and the hook still see the window beneath.
    unsafe fn create_overlay(bgra: &[u8], size: (i32, i32)) -> Result<HWND, String> {
        let (w, h) = size;
        let class = wide(CLASS_NAME);
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(overlay_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassExW failed: {}", GetLastError()));
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(format!("CreateWindowExW failed: {}", GetLastError()));
        }
        if let Err(e) = paint(hwnd, bgra, size, None) {
            DestroyWindow(hwnd);
            return Err(e);
        }
        SetTimer(hwnd, TIMER_ID, FAILSAFE_MS, None);
        Ok(hwnd)
    }

    /// Show `bgra` (`size`) in the layered window, at the size given: the window takes that size with it, and
    /// the place `at` in the same step when one is given (it stays where it is otherwise).
    unsafe fn paint(hwnd: HWND, bgra: &[u8], size: (i32, i32), at: Option<(i32, i32)>) -> Result<(), String> {
        let (w, h) = size;
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(screen, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        let mut result = Err("CreateDIBSection failed".to_string());
        if !dib.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len().min((w * h * 4) as usize));
            let old = SelectObject(mem, dib as _);
            let dest_size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = blend_at(SHOWN_ALPHA.load(Ordering::Acquire));
            let dest = at.map(|(x, y)| POINT { x, y });
            let dest_ptr = dest.as_ref().map_or(std::ptr::null(), |p| p as *const POINT);
            let ok = UpdateLayeredWindow(hwnd, screen, dest_ptr, &dest_size, mem, &src, 0, &blend, ULW_ALPHA);
            SelectObject(mem, old);
            result = if ok != 0 { Ok(()) } else { Err(format!("UpdateLayeredWindow failed: {}", GetLastError())) };
        }
        if !dib.is_null() {
            DeleteObject(dib as _);
        }
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        result
    }

    fn blend_at(alpha: u8) -> BLENDFUNCTION {
        BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: 0 }
    }

    /// One step of the picture's fade toward `TARGET_ALPHA`: the picture it holds, blended at the next alpha
    /// (no source: the picture and its place stay as they are). True when the fade has arrived.
    unsafe fn fade_tick(hwnd: HWND) -> bool {
        let target = TARGET_ALPHA.load(Ordering::Acquire);
        let next = super::fade_step(SHOWN_ALPHA.load(Ordering::Acquire), target);
        SHOWN_ALPHA.store(next, Ordering::Release);
        let blend = blend_at(next);
        let ok = UpdateLayeredWindow(
            hwnd,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0,
            &blend,
            ULW_ALPHA,
        );
        if ok == 0 {
            tracing::warn!(target: "dnd:tearoff", error = GetLastError(), "[live-follow] the picture could not be faded");
        }
        next == target
    }

    unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            // -1 is HTTRANSPARENT: the point belongs to whatever is beneath.
            WM_NCHITTEST => -1,
            // MA_NOACTIVATE.
            WM_MOUSEACTIVATE => 3,
            WM_ERASEBKGND => 1,
            WM_FOLLOW_FADE => {
                if !fade_tick(hwnd) {
                    SetTimer(hwnd, FADE_TIMER_ID, FADE_TICK_MS, None);
                }
                0
            }
            WM_TIMER if wp == FADE_TIMER_ID => {
                if fade_tick(hwnd) {
                    KillTimer(hwnd, FADE_TIMER_ID);
                }
                0
            }
            WM_FOLLOW_END | WM_TIMER => {
                DestroyWindow(hwnd);
                0
            }
            WM_FOLLOW_RESCALE => {
                rescale(hwnd);
                0
            }
            WM_FOLLOW_GRACE => {
                SetTimer(hwnd, TIMER_ID, GRACE_MS, None);
                0
            }
            WM_FOLLOW_RESIZE => {
                let taken = PENDING_REPAINT.lock().ok().and_then(|mut g| g.take());
                if let Some(repaint) = taken {
                    if let Err(e) = paint(hwnd, repaint.bgra.as_slice(), repaint.size, repaint.at) {
                        tracing::warn!(target: "dnd:tearoff", error = %e, "[live-follow] the picture could not be resized");
                    }
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::decode_bgra;

        fn jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
            let mut bytes = Vec::new();
            image::RgbImage::from_pixel(w, h, image::Rgb(rgb))
                .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
                .unwrap();
            bytes
        }

        #[test]
        fn a_picture_of_the_size_asked_comes_back_as_opaque_bgra() {
            let out = decode_bgra(&jpeg(16, 8, [200, 30, 30]), 16, 8).unwrap();
            assert_eq!(out.len(), 16 * 8 * 4);
            let (b, g, r, a) = (out[0], out[1], out[2], out[3]);
            assert!(r > 150 && g < 80 && b < 80, "red in BGR order, got {:?}", (b, g, r));
            assert_eq!(a, 255);
        }

        #[test]
        fn a_picture_of_another_size_is_scaled_to_the_window() {
            let out = decode_bgra(&jpeg(8, 8, [10, 10, 10]), 32, 20).unwrap();
            assert_eq!(out.len(), 32 * 20 * 4);
            assert!(out.chunks_exact(4).all(|px| px[3] == 255));
        }

        #[test]
        fn bytes_that_are_not_a_picture_are_refused() {
            assert!(decode_bgra(b"not a jpeg", 4, 4).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{alpha_of, fade_step, follow_origin, offset_within, past_edges, picture_wanted, place_within};

    #[test]
    fn a_faded_picture_is_never_solid_or_gone_by_accident() {
        assert_eq!(alpha_of(1.0), 255);
        assert_eq!(alpha_of(0.3), 77);
        // Out of range, or not a number: solid, or the least a picture is shown at.
        assert_eq!(alpha_of(7.0), 255);
        assert_eq!(alpha_of(0.0), 26);
        assert_eq!(alpha_of(-1.0), 26);
        assert_eq!(alpha_of(f64::NAN), 255);
    }

    #[test]
    fn a_fade_steps_to_its_target_both_ways_and_stops_on_it() {
        let run = |from: u8, to: u8| {
            let (mut at, mut steps) = (from, 0);
            while at != to {
                let next = fade_step(at, to);
                assert!(if from < to { next > at && next <= to } else { next < at && next >= to });
                at = next;
                steps += 1;
            }
            steps
        };
        assert_eq!(run(255, 77), 8);
        assert_eq!(run(77, 255), 8);
        assert_eq!(fade_step(77, 77), 77);
        assert_eq!(fade_step(250, 255), 255);
        assert_eq!(fade_step(5, 0), 0);
    }

    #[test]
    fn the_grab_keeps_its_place_on_a_resized_picture_and_comes_back_whole_at_the_panes_own_size() {
        let grab = (500, 30);
        // Half the size: the cursor is on the same spot of the pane.
        assert_eq!(offset_within(grab, (1000, 800), (500, 400)), (250, 15));
        // From the original grab, not from the smaller picture's offset.
        assert_eq!(offset_within(grab, (1000, 800), (1000, 800)), (500, 30));
        // Kept inside the picture.
        assert_eq!(offset_within((1200, -5), (1000, 800), (500, 400)), (499, 0));
    }

    #[test]
    fn a_resized_picture_is_placed_around_the_cursor_not_around_its_own_corner() {
        // A 1000 by 800 pane pressed near its right end, on a monitor it is well inside.
        let (cursor, grab, own, home) = ((1500, 600), (900, 40), (1000, 800), (0, 0, 3840, 2100));
        let at_full = place_within(cursor, offset_within(grab, own, own), own, home);
        assert_eq!(at_full, (600, 560));
        // At half the size, with the cursor where it was, the corner moves toward the cursor: the spot that
        // was pressed is still under it. Left at its old corner, the picture would be 450 px from the cursor.
        let half = (500, 400);
        let at_half = place_within(cursor, offset_within(grab, own, half), half, home);
        assert_eq!(at_half, (1050, 580));
        assert_eq!((cursor.0 - at_half.0, cursor.1 - at_half.1), (450, 20));
    }

    #[test]
    fn the_picture_keeps_its_offset_from_the_cursor() {
        assert_eq!(follow_origin((900, 500), (120, 30)), (780, 470));
        assert_eq!(follow_origin((10, 10), (120, 30)), (-110, -20));
    }

    #[test]
    fn a_window_tabs_picture_shows_only_below_the_tear_line() {
        assert!(picture_wanted((0, 301), Some(300), false, None, None));
        assert!(!picture_wanted((0, 300), Some(300), false, None, None));
        assert!(!picture_wanted((0, 120), Some(300), false, None, None));
    }

    #[test]
    fn a_window_tabs_picture_stays_hidden_over_another_window() {
        assert!(!picture_wanted((0, 900), Some(300), true, None, None));
    }

    #[test]
    fn a_panes_picture_with_no_quiet_area_shows_everywhere_from_the_first_move() {
        assert!(picture_wanted((0, 0), None, false, None, None));
        assert!(picture_wanted((0, -5_000), None, false, None, None));
        // Over another AgentMux window too.
        assert!(picture_wanted((0, 0), None, true, None, None));
    }

    #[test]
    fn a_panes_picture_is_not_shown_over_the_body_of_its_own_layout() {
        // The layout's body on screen: 100..1300 across, 133..933 down.
        let body = Some((100, 133, 1300, 933));
        // Over the body, to its last pixel: the layout shows the pane where it would land.
        assert!(!picture_wanted((700, 500), None, false, body, None));
        assert!(!picture_wanted((100, 133), None, false, body, None));
        assert!(!picture_wanted((1299, 932), None, false, body, None));
        // Over the window's tab bar above it, and outside the window on every side: the pane, as it is.
        assert!(picture_wanted((700, 120), None, false, body, None));
        assert!(picture_wanted((1300, 500), None, false, body, None));
        assert!(picture_wanted((99, 500), None, false, body, None));
        assert!(picture_wanted((700, 933), None, false, body, None));
        assert!(picture_wanted((-400, 500), None, false, body, None));
        // A window tab has a tear line and no quiet area: the body is where its picture shows.
        assert!(picture_wanted((700, 500), Some(133), false, body, None));
    }

    #[test]
    fn a_window_tabs_picture_shows_out_of_its_window_on_every_side_past_the_margin() {
        // A window at 100,100, 800 wide, its tear line at 141; a 30 px tab makes the margin.
        let past = past_edges((100, 100), 800, 30.0, 1.0);
        assert_eq!(past, (70, 70, 930));
        let shown = |x, y| picture_wanted((x, y), Some(141), false, None, Some(past));
        // Above: inside the margin nothing, past it the picture.
        assert!(!shown(400, 70));
        assert!(shown(400, 69));
        // Left and right, at the height of the strip.
        assert!(!shown(70, 120));
        assert!(shown(69, 120));
        assert!(!shown(929, 120));
        assert!(shown(930, 120));
        // Below the tear line it shows as before, in the window or not.
        assert!(shown(400, 142));
        // Over another AgentMux window a release joins it: no picture.
        assert!(!picture_wanted((400, -500), Some(141), true, None, Some(past)));
    }

    #[test]
    fn a_window_tabs_margin_follows_the_windows_monitor_and_its_scale() {
        // A monitor above and to the left: negative coordinates.
        let past = past_edges((-2000, -1400), 1200, 30.0, 1.5);
        assert_eq!(past, (-2045, -1445, -755));
        assert!(!picture_wanted((-1500, -1445), Some(-1340), false, None, Some(past)));
        assert!(picture_wanted((-1500, -1446), Some(-1340), false, None, Some(past)));
        // A monitor above the window's own is out of it, though its tear line is far below.
        assert!(picture_wanted((500, -900), Some(141), false, None, Some(past_edges((0, 0), 1920, 30.0, 1.0))));
    }
}
