// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Focus and overlay-clip ("pane airspace") operations for
//! `BrowserPaneManager`: `focus`, `defocus_all`, the Windows `SetWindowRgn`
//! clip workaround and its Linux/macOS Views-based equivalent
//! (`set_pane_overlay_clip`), plus their shared helpers (`clip_sig_whole`,
//! `clip_sig_clipped`, `rects_intersect`). Split out of `browser_panes/mod.rs`
//! — see that module's doc comment. What a Views pane shows under an overlay
//! on Windows and Linux is `views_clip`.

use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::{collections::HashMap, sync::LazyLock};

use cef::*;

use crate::state::AppState;

use super::BrowserPaneManager;
#[cfg(target_os = "macos")]
use super::overlay_holes;

/// The overlay rects (main-window client px) last applied to each window's child-window panes. A pane that is
/// resized or moved afterwards is clipped again from these (`reapply_hwnd_clip`), so the region it carries is
/// never the one built for the size it had.
#[cfg(target_os = "windows")]
static HWND_OVERLAYS: LazyLock<parking_lot::Mutex<HashMap<String, Vec<(i32, i32, i32, i32)>>>> = LazyLock::new(Default::default);

/// The args of `browser_panes_set_overlay_clip`: the window the rects belong to, the rects themselves (in that
/// window's client pixels), and which of them are passive (a toast). Shared by the HTTP handler (`ipc.rs`) and the
/// process-message lane (`ipc_query.rs`), so both read the same shape.
pub(crate) fn parse_overlay_clip_args(
    args: &serde_json::Value,
) -> (String, Vec<(i32, i32, i32, i32)>, Vec<bool>) {
    let window_label = args
        .get("window_label")
        .and_then(|v| v.as_str())
        .unwrap_or("main")
        .to_string();
    let (rects, passive): (Vec<(i32, i32, i32, i32)>, Vec<bool>) = args
        .get("rects")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let x = item.get("x")?.as_i64()? as i32;
                    let y = item.get("y")?.as_i64()? as i32;
                    let w = item.get("w")?.as_i64()? as i32;
                    let h = item.get("h")?.as_i64()? as i32;
                    let passive = item.get("passive").and_then(|v| v.as_bool()).unwrap_or(false);
                    Some(((x, y, w, h), passive))
                })
                .unzip()
        })
        .unwrap_or_default();
    (window_label, rects, passive)
}

impl BrowserPaneManager {
    /// Tell every live pane browser it has lost focus, at the Chromium level.
    /// Panes in `Closing` are skipped — their HWND may be mid-destruction and
    /// `set_focus(0)` against it can hit an invalid render widget.
    pub fn defocus_all(&self, state: &Arc<AppState>) {
        // Phase H.1.b + H.2.b — read live labels via reducer-aware helper,
        // then look up each browser via reducer-aware helper. Both with
        // fallback + drift logging.
        let labels = state.live_browser_pane_labels();
        for label in &labels {
            if let Some(browser) = state.get_browser(label) {
                if let Some(host) = browser.host() {
                    host.set_focus(0);
                }
            }
        }
    }

    /// Apply a clip region to every live pane HWND that subtracts the given
    /// overlay rects (in main-window client coordinates). The pane renders
    /// normally outside the overlay region; inside it, the HWND is
    /// transparent so the DOM overlay painted at the same screen position
    /// shows through.
    ///
    /// This is the Win32 "airspace" workaround — native HWNDs always paint
    /// above DOM regardless of CSS z-index, and `SetWindowRgn` is the one
    /// mechanism that lets DOM bleed through a specific region of a child
    /// HWND. Empty `overlay_rects` restores full pane visibility.
    ///
    /// Windows only. Linux and macOS use the Views-based equivalent below,
    /// which hides an overlapped pane instead of clipping it.
    ///
    /// `window_label` scopes the clip to panes whose top-level ancestor
    /// matches the requesting window. Without it, a modal opened in
    /// window B would clip panes in window A (see Codex P1 on PR #544).
    /// Empty string matches today's legacy callers that don't know their
    /// window label — falls through to the no-filter behaviour for
    /// back-compat until every caller is updated.
    #[cfg(target_os = "windows")]
    pub fn set_pane_overlay_clip_hwnd(
        &self,
        state: &Arc<AppState>,
        window_label: &str,
        overlay_rects: &[(i32, i32, i32, i32)],
    ) {
        self.clip_hwnd_panes(state, window_label, overlay_rects, false);
    }

    /// `set_pane_overlay_clip_hwnd`'s body. `on_ui_thread`: the caller is the UI thread, which must never wait for
    /// the clip cache (`lock_clip_cache`).
    #[cfg(target_os = "windows")]
    fn clip_hwnd_panes(
        &self,
        state: &Arc<AppState>,
        window_label: &str,
        overlay_rects: &[(i32, i32, i32, i32)],
        on_ui_thread: bool,
    ) {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, DeleteObject, InvalidateRect, MapWindowPoints, SetWindowRgn,
            RGN_DIFF,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetWindowRect, GA_ROOT,
        };

        // What this clip is scoped to. A caller that names no window (the legacy `window_label: ""`)
        // clips every pane, as it always has. A clip that NAMES a window which cannot be resolved is
        // refused: its overlay rects are in that window's client coordinates, so applying them to
        // every live pane punches its holes into panes of other windows — a browser pane in a
        // floating window showed a full-height hole from another window's overlay this way (#49748).
        let scope = resolve_clip_scope(state, window_label);
        if scope == ClipScope::Nothing {
            tracing::info!(
                window = window_label,
                overlays = overlay_rects.len(),
                "[pane-airspace] clip refused: it names a window that is not known, so it would clip every pane"
            );
            return;
        }
        let requesting_top_level: *mut std::ffi::c_void = match scope {
            ClipScope::Window(top) => top as *mut std::ffi::c_void,
            _ => std::ptr::null_mut(),
        };

        // Phase H.1.b + H.2.b — labels via reducer-aware helper; per-label
        // browser lookup via reducer-aware helper. Drops the held-across-loop
        // legacy lock; each iteration now snapshots independently.
        let labels = state.live_browser_pane_labels();
        for label in &labels {
            let browser = match state.get_browser(label) {
                Some(b) => b,
                None => continue,
            };
            let host = match browser.host() {
                Some(h) => h,
                None => continue,
            };
            let hwnd_raw = host.window_handle();
            if hwnd_raw.0.is_null() {
                continue;
            }
            let pane_hwnd = hwnd_raw.0 as *mut std::ffi::c_void;

            trace_floater_pane(window_label, label, pane_hwnd, requesting_top_level, overlay_rects);
            // Window-scope filter: skip panes whose top-level HWND differs from the requesting
            // window's. A scope of `EveryPane` is the legacy caller, which names no window.
            let pane_top = unsafe { GetAncestor(pane_hwnd as _, GA_ROOT) as isize };
            if !clip_applies(scope, pane_top) {
                continue;
            }

            // App-owned wrapper HWND (browser_pane::wrapper — see its module
            // doc and SPEC_BROWSER_PANE_WINDOWS_TEARDOWN_SPIKE_2026_07_03.md)
            // sits directly between `pane_hwnd` and its host window and is
            // kept congruent with it (same origin, same size — its own
            // `WM_SIZE` handler resizes CEF's child to exactly fill it, see
            // `wrapper.rs`). `SetWindowRgn` only changes hit-testing for the
            // HWND it's called on: clipping `pane_hwnd` alone stops IT from
            // painting/claiming the hole, but Win32 hit-testing for a point
            // inside that hole then resolves to `pane_hwnd`'s own parent —
            // the wrapper — which still claims its full, unclipped
            // rectangle there. The wrapper's window class paints nothing of
            // its own (`hbrBackground: null`) so the DOM underneath still
            // shows through visually (matches "renders fine"), but its
            // `WM_LBUTTONDOWN`/`WM_MOUSEMOVE` fall through to
            // `DefWindowProcW` unhandled — the input is silently absorbed
            // there instead of reaching the DOM (matches "hover/click
            // no-op"). See docs/analysis/ANALYSIS_WINDOWS_PANE_OVERLAY_WRAPPER_HITTEST_GAP_2026_07_13.md.
            // Every region applied to `pane_hwnd` below must therefore also
            // be applied to the wrapper, in the same wrapper-local
            // coordinates (congruent, so no separate coordinate math is
            // needed). `None` only if the wrapper hasn't been created yet /
            // already torn down (a real race, not the common case — every
            // embedded pane creation on Windows creates one unconditionally,
            // `browser_pane/creation.rs`); degrade gracefully by clipping
            // just the pane in that case rather than failing the whole call.
            let wrapper_hwnd = crate::browser_pane::wrapper::peek_wrapper_hwnd(label)
                .map(|h| h as *mut std::ffi::c_void);

            unsafe {
                // Empty overlay list = restore full visibility (region=NULL).
                // bRedraw=FALSE (0) — see #1097 fix #5. With bRedraw=TRUE
                // SetWindowRgn does a SYNCHRONOUS redraw inside the call
                // (it sends WM_WINDOWPOSCHANGING/CHANGED + a paint pass),
                // which serializes against the IPC handler. Passing FALSE
                // updates the region without painting; an explicit
                // InvalidateRect schedules WM_PAINT for the NEXT message
                // pump tick. For a menu hover that re-fires this code path
                // several times per gesture, that's a material win.
                if overlay_rects.is_empty() {
                    // Skip if this pane is already at full visibility (same HWND,
                    // already restored) — avoids a redundant SetWindowRgn +
                    // repaint every call while any overlay is open elsewhere.
                    //
                    // The cache guard is held across check → apply → record so
                    // the sequence is atomic. This handler runs INLINE on a
                    // multi-threaded tokio worker (ipc.rs — no UI-thread marshal,
                    // unlike the non-Windows path), so two concurrent clips for
                    // the same pane could otherwise interleave their SetWindowRgn
                    // vs cache.insert and leave the recorded sig disagreeing with
                    // the live region — a later wrong-skip.
                    let sig = clip_sig_whole(pane_hwnd as isize);
                    let Some(mut cache) = lock_clip_cache(state, on_ui_thread) else { continue };
                    if cache.get(label).copied() == Some(sig) {
                        continue;
                    }
                    let applied = SetWindowRgn(pane_hwnd as _, std::ptr::null_mut(), 0) != 0;
                    // The pane is being made WHOLE again — the previously
                    // hidden sub-area needs to repaint its content. We
                    // don't track the diff yet (Phase 2 follow-up), so
                    // invalidate the entire pane; CEF will paint only
                    // dirty regions on the next pump.
                    InvalidateRect(pane_hwnd as _, std::ptr::null(), 0);
                    // Restore the wrapper's region too — see the wrapper_hwnd
                    // comment above. Not gated on `applied`/cached separately:
                    // the wrapper and pane_hwnd always change in lockstep, so
                    // the pane's own sig is the correct gate for both.
                    if let Some(wrapper_hwnd) = wrapper_hwnd {
                        SetWindowRgn(wrapper_hwnd as _, std::ptr::null_mut(), 0);
                        InvalidateRect(wrapper_hwnd as _, std::ptr::null(), 0);
                    }
                    // Only record the sig if the region actually applied; on a
                    // (rare) SetWindowRgn failure leave the entry unset so the
                    // next call retries instead of skipping a clip that never
                    // landed.
                    if applied {
                        cache.insert(label.clone(), sig);
                    }
                    continue;
                }

                // Resolve the pane's position in its parent (main window)
                // client coords so we can translate overlay rects (which
                // arrive in main-window client coords from the frontend)
                // into pane-local coords for the region API.
                //
                // GA_ROOT, not single-hop GetParent: since
                // SPEC_BROWSER_PANE_WINDOWS_TEARDOWN_SPIKE_2026_07_03.md,
                // `pane_hwnd` (CEF's own HWND) is a WS_CHILD of our own
                // wrapper HWND, not directly of main — GetParent would
                // resolve to the wrapper (whose client coords are always
                // (0,0)-origin at the pane's own size), not main, silently
                // breaking this translation. GA_ROOT walks past any number
                // of intermediate layers to the actual top-level window,
                // which is what "main window client coords" means here —
                // same pattern already used above for requesting_top_level.
                let parent = GetAncestor(pane_hwnd as _, GA_ROOT);
                if parent.is_null() {
                    continue;
                }
                let mut pane_rect: RECT = std::mem::zeroed();
                if GetWindowRect(pane_hwnd as _, &mut pane_rect) == 0 {
                    continue;
                }
                // Convert pane_rect from screen coords to parent client
                // coords by mapping its two corner points.
                let pts_ptr = &mut pane_rect as *mut RECT as *mut POINT;
                MapWindowPoints(std::ptr::null_mut(), parent, pts_ptr, 2);

                let pane_w = pane_rect.right - pane_rect.left;
                let pane_h = pane_rect.bottom - pane_rect.top;
                if pane_w <= 0 || pane_h <= 0 {
                    continue;
                }
                trace_floater_region(window_label, label, &pane_rect, overlay_rects);

                // Skip if the region we'd compute is identical to the one
                // already applied to this HWND (same geometry + same overlays).
                //
                // As in the whole-visibility branch above, the cache guard is
                // held across check → build → apply → record so a concurrent
                // clip for the same pane (this handler runs inline on a
                // multi-threaded tokio worker) can't interleave SetWindowRgn and
                // cache.insert and desync the recorded sig from the live region.
                let sig = clip_sig_clipped(
                    pane_hwnd as isize,
                    pane_rect.left,
                    pane_rect.top,
                    pane_w,
                    pane_h,
                    overlay_rects,
                );
                let Some(mut cache) = lock_clip_cache(state, on_ui_thread) else { continue };
                if cache.get(label).copied() == Some(sig) {
                    continue;
                }

                // Build a region in pane-local coords: start with full pane,
                // subtract every overlay rect that intersects it. Factored
                // into a closure because it must run TWICE — once per
                // target HWND — since `SetWindowRgn` takes ownership of the
                // region handle it's given on success, so the same GDI
                // region object can't be handed to two different windows.
                // The wrapper is congruent with `pane_hwnd` (same origin,
                // same size — see the wrapper_hwnd comment above), so the
                // exact same `pane_w`/`pane_h`/`pane_rect` inputs apply to
                // both without any extra coordinate math.
                let build_region = || -> *mut std::ffi::c_void {
                    let region = CreateRectRgn(0, 0, pane_w, pane_h);
                    if region.is_null() {
                        return region;
                    }
                    for (ox, oy, ow, oh) in overlay_rects {
                        // Translate overlay rect (window client coords) →
                        // pane-local coords by subtracting pane's window pos.
                        let left = ox - pane_rect.left;
                        let top = oy - pane_rect.top;
                        let right = left + ow;
                        let bottom = top + oh;
                        // Skip if no intersection with the pane's local bounds.
                        if right <= 0 || bottom <= 0 || left >= pane_w || top >= pane_h {
                            continue;
                        }
                        let overlay_rgn = CreateRectRgn(left, top, right, bottom);
                        if !overlay_rgn.is_null() {
                            CombineRgn(region, region, overlay_rgn, RGN_DIFF);
                            DeleteObject(overlay_rgn as _);
                        }
                    }
                    region
                };

                let region = build_region();
                if region.is_null() {
                    continue;
                }
                // SetWindowRgn takes ownership of the region handle on
                // success; the system frees it when the window is destroyed
                // or a new region is set. On FAILURE ownership stays with us,
                // so we DeleteObject the region below to avoid a GDI leak.
                // bRedraw=FALSE — async paint via InvalidateRect below.
                // See the empty-overlay branch above for the rationale.
                let applied = SetWindowRgn(pane_hwnd as _, region as _, 0) != 0;
                // The clip may have GROWN (more area hidden) or SHRUNK
                // (less area hidden); we don't track the diff yet, so
                // invalidate the whole pane. CEF dirty-region painting
                // keeps the actual GPU work proportional to the change.
                InvalidateRect(pane_hwnd as _, std::ptr::null(), 0);
                // Same clip on the wrapper — see the wrapper_hwnd comment
                // above for why this is required, not optional, for
                // hover/click to reach the DOM inside the punched hole. A
                // second, independently-created region handle (never the
                // same handle passed to pane_hwnd above — see the ownership
                // note). Best-effort: a wrapper-side failure here doesn't
                // block the pane's own clip from being recorded, matching
                // the "degrade gracefully" stance for a missing wrapper_hwnd
                // above.
                if let Some(wrapper_hwnd) = wrapper_hwnd {
                    let wrapper_region = build_region();
                    if !wrapper_region.is_null() {
                        if SetWindowRgn(wrapper_hwnd as _, wrapper_region as _, 0) == 0 {
                            DeleteObject(wrapper_region as _);
                        }
                        InvalidateRect(wrapper_hwnd as _, std::ptr::null(), 0);
                    }
                }
                // Only record the sig when the region actually applied (matches
                // the whole-visibility branch); on failure free the orphaned
                // region and leave the entry unset so the next call retries.
                if applied {
                    cache.insert(label.clone(), sig);
                } else {
                    DeleteObject(region as _);
                }
            }
        }
        // Prune cache entries for panes no longer live (closed/destroyed),
        // bounding the map. Labels are never reused for a different pane, so a
        // dropped entry only means the next clip for a (re)created pane applies
        // fresh — which is correct.
        if let Some(mut cache) = lock_clip_cache(state, on_ui_thread) {
            cache.retain(|k, _| labels.iter().any(|l| l == k));
        }
        tracing::info!(
            pane_count = labels.len(),
            overlay_count = overlay_rects.len(),
            "[pane-airspace] applied overlay clip to pane HWNDs",
        );
    }
    /// Linux/macOS — equivalent of the Windows SetWindowRgn airspace
    /// workaround, but built on Views instead of HWND clip regions.
    ///
    /// `add_overlay_view` puts the pane on a higher z-layer than the host UI
    /// BrowserView, so any host-side modal/dropdown/contextmenu that overlaps
    /// a pane rect renders UNDERNEATH the pane and becomes unclickable. We
    /// can't punch a clip hole through an Aura View the way Win32 SetWindowRgn
    /// does on an HWND. The pragmatic workaround: when ANY overlay rect
    /// overlaps a pane's bounds, hide that pane (`set_visible(false)`); when
    /// no overlay rect intersects, show it again. The DOM modal renders in
    /// the host UI BrowserView underneath, becomes the topmost paint at that
    /// rect, and the pane's content briefly disappears — same UX trade-off
    /// the Windows path makes (Win32 punches a hole; we hide the whole pane).
    /// (Codex P1 on PR #682.)
    ///
    /// Future improvement: only hide the overlapping fraction of the pane
    /// (would need a per-overlay set_size + position trick or a custom Layout).
    /// Hiding the whole pane is acceptable for now — the airspace problem only
    /// arises when modals open over panes, which is a transient case.
    ///
    /// `_window_label` is currently ignored on this path because we only
    /// support a single primary window for panes (sub-window panes are a
    /// follow-up — see PR #682's "Risks / follow-ups" section).
    /// (See doc comment for the cfg(target_os = "windows") variant.)
    /// Linux/macOS body — marshalled to the CEF UI thread because
    /// `OverlayController::set_visible` and `bounds()` are UI-thread-only.
    /// IPC handler runs on tokio so we post a task and return immediately.
    /// `window_label` filters which panes get visibility-managed: only those
    /// attached to the requesting window are affected.
    pub fn set_pane_overlay_clip(
        &self,
        state: &Arc<AppState>,
        window_label: &str,
        overlay_rects: &[(i32, i32, i32, i32)],
        passive: &[bool],
    ) {
        if crate::pane_backend::window_is_views(state, window_label) {
            self.set_pane_overlay_clip_views(state, window_label, overlay_rects, passive);
        } else {
            #[cfg(target_os = "windows")]
            {
                HWND_OVERLAYS.lock().insert(window_label.to_string(), overlay_rects.to_vec());
                self.set_pane_overlay_clip_hwnd(state, window_label, overlay_rects);
            }
        }
    }

    /// Clip the window's child-window panes again with the overlays last applied, after panes were placed. A
    /// pane's region is built from the pane's size when the clip is applied; a pane that grows or moves later
    /// would keep the old one (its new area cut off) until the next clip message, which does not come when the
    /// overlay itself did not change (the size tag's hole while the pointer rests). `set_pane_overlay_clip_hwnd`
    /// skips a pane whose region would be the same, so this costs one `GetWindowRect` per pane when nothing moved.
    #[cfg(target_os = "windows")]
    pub(super) fn reapply_hwnd_clip(&self, state: &Arc<AppState>, window_label: &str) {
        let rects = match HWND_OVERLAYS.lock().get(window_label) {
            Some(r) if !r.is_empty() => r.clone(),
            _ => return,
        };
        self.clip_hwnd_panes(state, window_label, &rects, true);
    }

    /// The Views body of `set_pane_overlay_clip` (Windows calls it in Views pane mode).
    /// `passive[i]` marks `overlay_rects[i]` as shown over the page without taking it over (a toast);
    /// only macOS acts on it (`overlay_holes`).
    pub fn set_pane_overlay_clip_views(
        &self,
        state: &Arc<AppState>,
        window_label: &str,
        overlay_rects: &[(i32, i32, i32, i32)],
        passive: &[bool],
    ) {
        // Publish to AppState so resize_browser_pane_view can consult the
        // same authoritative rect list when computing pane visibility on
        // its own code path. Without this, a positive-dimension resize
        // (e.g. user drags a splitter while a DOM modal is open) would
        // call set_visible(1) and re-expose the pane on top of the modal.
        // See state::pane_overlay_rects doc comment.
        state
            .pane_overlay_rects
            .lock()
            .insert(window_label.to_string(), overlay_rects.to_vec());

        let mut task = SetPaneOverlayClipViewsTask::new(
            state.clone(),
            window_label.to_string(),
            overlay_rects.to_vec(),
            passive.to_vec(),
        );
        cef::post_task(cef::ThreadId::UI, Some(&mut task));
    }

    /// Give keyboard focus to the pane's child HWND so keystrokes reach the
    /// embedded page. Called by the frontend's ViewModel.giveFocus() when the
    /// pane becomes the active layout node — without this, focus falls back to
    /// the main window's invisible "dummy-focus" input and keystrokes vanish.
    ///
    /// No-ops if the pane is `Closing`: a SetFocus against a HWND that CEF is
    /// concurrently tearing down is the exact race documented in
    /// `SPEC_BROWSER_PANE_LIFECYCLE.md` §5 race #2.
    pub fn focus(&self, block_id: &str, state: &Arc<AppState>) {
        // Windows: a selection for the window's input owner, which moves the
        // keyboard (`give_keyboard`) on the UI thread if and when it should.
        let views = crate::pane_backend::pane_is_views(state, block_id);
        #[cfg(target_os = "windows")]
        if !views {
            crate::input_owner::windows::select_pane(state, block_id);
        }
        // macOS and Linux: the same, through the Views adapter (macOS: the page
        // only gets keystrokes while its overlay NSWindow is the key window).
        // A pane that can't take focus yet keeps the selection until it can.
        if views {
            crate::input_owner::views::select_pane(state, block_id);
        }
    }

    /// Give pane `block_id`'s page the keyboard, in Chromium and in Win32. The
    /// input owner's `FocusPane` effect; runs on the UI thread, where Win32
    /// `SetFocus` works for the pane's windows.
    #[cfg(target_os = "windows")]
    pub fn give_keyboard(&self, block_id: &str, state: &Arc<AppState>) {
        let Some(browser) = self.live_browser(state, block_id) else { return };
        let Some(host) = browser.host() else { return };
        host.set_focus(1);
        let hwnd = host.window_handle();
        if !hwnd.0.is_null() {
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd.0 as _);
            }
        }
    }
}

/// A floating window's overlays are logged once per pane: which top-level the window and the pane
/// resolve to, and whether the filter lets the pane through. A page drawn over a floater's palette
/// is decided by these (`[browser-bounds]`).
#[cfg(target_os = "windows")]
fn trace_floater_pane(
    window_label: &str,
    label: &str,
    pane_hwnd: *mut std::ffi::c_void,
    requesting_top_level: *mut std::ffi::c_void,
    overlay_rects: &[(i32, i32, i32, i32)],
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    if !window_label.starts_with("floating-") {
        return;
    }
    let pane_top = unsafe { GetAncestor(pane_hwnd as _, GA_ROOT) };
    tracing::info!(
        window_label,
        pane = %label,
        requesting_top_level = (requesting_top_level as isize),
        pane_top = (pane_top as isize),
        overlays = overlay_rects.len(),
        "[browser-bounds] floater overlay clip: pane considered"
    );
}

/// The pane rect (left, top, width, height) and the overlays a floater's region is built from.
#[cfg(target_os = "windows")]
fn trace_floater_region(
    window_label: &str,
    label: &str,
    pane_rect: &windows_sys::Win32::Foundation::RECT,
    overlay_rects: &[(i32, i32, i32, i32)],
) {
    if !window_label.starts_with("floating-") {
        return;
    }
    let (w, h) = (pane_rect.right - pane_rect.left, pane_rect.bottom - pane_rect.top);
    tracing::info!(
        window_label,
        pane = %label,
        pane_rect = ?(pane_rect.left, pane_rect.top, w, h),
        overlay_rects = ?overlay_rects,
        "[browser-bounds] floater overlay clip: region built from"
    );
}

/// The pane clip cache, which `clip_hwnd_panes` holds across `SetWindowRgn`. A worker thread may hold it while that
/// call waits for the UI thread to handle a window message, so the UI thread never waits for it: it takes it only if
/// it is free and otherwise skips this pane or pass (the next placement tries again). Other threads wait as before.
#[cfg(target_os = "windows")]
fn lock_clip_cache(
    state: &AppState,
    on_ui_thread: bool,
) -> Option<parking_lot::MutexGuard<'_, HashMap<String, u64>>> {
    if on_ui_thread {
        state.pane_clip_cache.try_lock()
    } else {
        Some(state.pane_clip_cache.lock())
    }
}

/// Signature of the clip a pane should have, used by `set_pane_overlay_clip`
/// to skip a redundant `SetWindowRgn` when nothing changed. The HWND value is
/// folded in so a recreated pane (new HWND under a reused label) never matches a
/// stale entry — see `AppState::pane_clip_cache`. Within-process only (the hash
/// need not be stable across runs).
#[cfg(target_os = "windows")]
fn clip_sig_whole(hwnd: isize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    0u8.hash(&mut h); // tag: full visibility (region = NULL)
    hwnd.hash(&mut h);
    h.finish()
}

#[cfg(target_os = "windows")]
fn clip_sig_clipped(
    hwnd: isize,
    pane_left: i32,
    pane_top: i32,
    pane_w: i32,
    pane_h: i32,
    overlay_rects: &[(i32, i32, i32, i32)],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut h); // tag: clipped
    hwnd.hash(&mut h);
    // The applied region is a deterministic function of the pane's screen
    // position/size and the overlay rects, so hashing those inputs is a faithful
    // signature: identical inputs ⇒ identical region (no false cache hit). A
    // non-intersecting rect that changes only yields a false MISS (a harmless
    // redundant re-apply), never a false hit.
    pane_left.hash(&mut h);
    pane_top.hash(&mut h);
    pane_w.hash(&mut h);
    pane_h.hash(&mut h);
    overlay_rects.hash(&mut h);
    h.finish()
}

// Views pane-airspace task (Linux, macOS, and Windows in Views pane mode) —
// fired by `set_pane_overlay_clip_views`. For each live OverlayController of the
// window, cut the overlay rects out of it (`views_clip` on Windows and Linux, the
// hole mask on macOS). It is the equivalent of the Windows SetWindowRgn airspace
// dance for HWND panes.
wrap_task! {
    pub struct SetPaneOverlayClipViewsTask {
        state: Arc<AppState>,
        // Only panes attached to this window get visibility-managed; panes
        // in other windows are unaffected by overlay rects from this window.
        // Mirrors the window_label filtering in the Windows path.
        window_label: String,
        overlay_rects: Vec<(i32, i32, i32, i32)>,
        // Whether each of `overlay_rects` is a passive overlay (a toast), by index; may be shorter.
        passive: Vec<bool>,
    }

    impl Task {
        fn execute(&self) {
            apply_overlay_clip_views(&self.state, &self.window_label, &self.overlay_rects, &self.passive);
        }
    }
}

/// The Views clip itself, on the CEF UI thread: for each live OverlayController of the window, cut the overlay
/// rects out of it (`views_clip` on Windows and Linux, the hole mask on macOS) — the equivalent of the Windows
/// `SetWindowRgn` airspace dance for HWND panes. Called by `SetPaneOverlayClipViewsTask` (the HTTP handler) and
/// inline by `apply_overlay_clip_on_ui_thread` (the process-message lane), so both apply exactly the same cut.
fn apply_overlay_clip_views(
    state: &Arc<AppState>,
    window_label: &str,
    overlay_rects: &[(i32, i32, i32, i32)],
    passive: &[bool],
) {
    // Snapshot the (pane label, parent window label, controller) tuples,
    // filter by parent-window-label matching the requesting window,
    // drop the mutex before any FFI call (snapshot-and-drop discipline
    // per docs/specs/SPEC_PHASE_F_HOST_REDUCER §6).
    let live: Vec<(String, cef::OverlayController)> = state
        .browser_pane_overlays
        .lock()
        .iter()
        .filter(|(_, (win_label, _))| win_label == window_label)
        .map(|(k, (_, c))| (k.clone(), c.clone()))
        .collect();
    for (label, controller) in live {
        apply_views_clip_to_pane(state, window_label, &label, &controller, overlay_rects, passive);
    }
}

/// One pane's cut on macOS: a hole mask over the overlay rects, so the page stays live around them. The pane is
/// hidden whole only as the fallback when the window lookup fails.
#[cfg(target_os = "macos")]
fn apply_views_clip_to_pane(
    state: &Arc<AppState>,
    window_label: &str,
    label: &str,
    controller: &cef::OverlayController,
    overlay_rects: &[(i32, i32, i32, i32)],
    passive: &[bool],
) {
    use cef::ImplOverlayController;
    // On macOS, `controller.bounds()` cannot be trusted here — CEF
    // Views' own set_size/set_position are permanent no-ops on
    // NativeWidgetMacNSWindow, so bounds() reflects a stale,
    // wrong-scale (DIP, not physical-px) rect rather than the real
    // on-screen frame we committed via raw ObjC setFrame:. Using it
    // made the intersection test silently miss real overlaps —
    // visible stayed `true` while a DOM menu was drawn on top, so
    // the pane kept intercepting clicks meant for the DOM even
    // though it painted correctly underneath. Use the maintained
    // physical-rect cache instead; see
    // `AppState::browser_pane_physical_rects`. Fall back to
    // bounds() if the cache somehow has no entry yet (shouldn't
    // happen — creation seeds it before any overlay-clip can run).
    let pane_rect = state
        .browser_pane_physical_rects
        .lock()
        .get(label)
        .copied()
        .unwrap_or_else(|| {
            let pb = controller.bounds();
            (pb.x, pb.y, pb.width, pb.height)
        });
    let (px, py, pw, ph) = pane_rect;
    if pw <= 0 || ph <= 0 {
        // Tab inactive (placeholder collapsed) — keep hidden.
        controller.set_visible(0);
        return;
    }
    // Hole punch (Windows SetWindowRgn parity): mask out the
    // overlay∩pane rects instead of hiding the whole pane. The
    // pane stays LIVE and visible around the holes; the DOM
    // overlay shows through them, and transparent pixels
    // click-through to the main window. Whole-pane hide (and
    // the frontend freeze-frame that compensated for it) only
    // remains as the fallback when the overlay NSWindow can't
    // be found. See ui_tasks/pane_hole_mask.rs.
    let holes = overlay_holes::holes_in_pane(pane_rect, overlay_rects, passive);
    let hole_rects: Vec<(i32, i32, i32, i32)> = holes.iter().map(|h| h.rect).collect();
    let wnum = state
        .browser_pane_overlay_wnums
        .lock()
        .get(label)
        .copied()
        .unwrap_or(0);
    let masked = crate::ui_tasks::pane_hole_mask::apply_pane_overlay_hole_mask(
        wnum,
        pane_rect,
        &hole_rects,
        overlay_holes::mouse_routing(&holes),
    );
    if overlay_holes::takes_keys(&holes) {
        // A DOM menu/popover is open over this pane and the
        // whole overlay now ignores the mouse: the keyboard
        // belongs to that DOM overlay too (Escape to close,
        // typing into a popover field), not the page under it.
        // Only when THIS pane holds the keyboard — an overlay
        // over pane A must not take it from pane B's page.
        // A passive overlay (a toast) takes nothing: the page
        // keeps the keyboard while it is shown over it.
        crate::ui_tasks::reclaim_key_from_pane(label);
    }
    if masked {
        controller.set_visible(1);
    } else {
        // Fallback: window lookup failed — old whole-pane hide.
        let visible = holes.is_empty();
        controller.set_visible(if visible { 1 } else { 0 });
    }
    tracing::debug!(
        label = %label,
        window_label = %window_label,
        masked, hole_count = holes.len(),
        pane_x = px, pane_y = py, pane_w = pw, pane_h = ph,
        overlay_count = overlay_rects.len(),
        "[pane-airspace] views: applied hole mask"
    );
}

/// One pane's cut on the other Views platforms (and Windows in Views pane mode): the same cut the resize path
/// makes (`resize_browser_pane_view`), from the overlay rects just published in AppState, so the two agree.
#[cfg(not(target_os = "macos"))]
fn apply_views_clip_to_pane(
    state: &Arc<AppState>,
    window_label: &str,
    label: &str,
    controller: &cef::OverlayController,
    overlay_rects: &[(i32, i32, i32, i32)],
    _passive: &[bool],
) {
    let visible = super::views_clip::refresh(state, label, window_label, controller, None);
    tracing::debug!(
        label = %label,
        window_label = %window_label,
        visible,
        overlay_count = overlay_rects.len(),
        "[pane-airspace] views: applied the cut"
    );
}

/// Apply a clip inline, on the CEF UI thread the process-message lane runs on (`ipc_query.rs`). The tab-switch
/// cover uses this: over HTTP the clip also waits for a round trip and a `post_task` hop, and a native page that
/// was on screen stays over the cover for a frame or two (task #49761). False when the window's panes are not
/// Views panes (Windows child windows): their clip is applied by the HTTP handler itself.
pub(crate) fn apply_overlay_clip_on_ui_thread(
    state: &Arc<AppState>,
    window_label: &str,
    overlay_rects: &[(i32, i32, i32, i32)],
    passive: &[bool],
) -> bool {
    if !crate::pane_backend::window_is_views(state, window_label) {
        return false;
    }
    // The same publication `set_pane_overlay_clip_views` makes, so `resize_browser_pane_view` agrees with this clip.
    state
        .pane_overlay_rects
        .lock()
        .insert(window_label.to_string(), overlay_rects.to_vec());
    apply_overlay_clip_views(state, window_label, overlay_rects, passive);
    true
}

/// What a clip's `window_label` scopes it to. A clip carries overlay rects in ONE window's client
/// coordinates; which panes may receive them is decided here, never by the rects being plausible.
#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipScope {
    /// A caller that names no window (`window_label: ""`): every pane, as it was before window scoping.
    EveryPane,
    /// One window's panes, by the window's top-level HWND (the label resolved to it).
    Window(isize),
    /// The label names a window that cannot be resolved (a stale label, or a window whose browser is
    /// not registered yet — mid-reload, just promoted from a pool window): nothing at all.
    Nothing,
}

/// `window_label`'s scope, given the top-level HWND it resolved to (`None`: it did not resolve).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn clip_scope(window_label: &str, resolved_top_level: Option<isize>) -> ClipScope {
    if window_label.is_empty() {
        return ClipScope::EveryPane;
    }
    match resolved_top_level {
        Some(top) => ClipScope::Window(top),
        None => ClipScope::Nothing,
    }
}

/// Whether a pane whose top-level HWND is `pane_top` may receive a clip with this `scope`.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn clip_applies(scope: ClipScope, pane_top: isize) -> bool {
    match scope {
        ClipScope::EveryPane => true,
        ClipScope::Window(top) => top == pane_top,
        ClipScope::Nothing => false,
    }
}

/// What a clip from `window_label` is scoped to, resolving the window's top-level HWND from the browser
/// this host has registered under that label. `ClipScope::Nothing` when the label names no window it knows.
#[cfg(target_os = "windows")]
fn resolve_clip_scope(state: &AppState, window_label: &str) -> ClipScope {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

    if window_label.is_empty() {
        return ClipScope::EveryPane;
    }
    // Phase H.2.b — reducer-aware lookup with fallback.
    let hwnd = state.get_browser(window_label).and_then(|b| b.host()).map(|host| host.window_handle());
    match hwnd {
        Some(h) if !h.0.is_null() => {
            clip_scope(window_label, Some(unsafe { GetAncestor(h.0 as _, GA_ROOT) as isize }))
        }
        _ => clip_scope(window_label, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_naming_a_known_window_reaches_only_that_windows_panes() {
        let scope = clip_scope("main", Some(0x1234));
        assert_eq!(scope, ClipScope::Window(0x1234));
        assert!(clip_applies(scope, 0x1234));
        assert!(!clip_applies(scope, 0x9999), "a pane of another window keeps its own region");
    }

    #[test]
    fn a_clip_naming_no_window_still_reaches_every_pane() {
        // The legacy caller: it does not know its window. Unchanged behaviour, kept on purpose.
        assert_eq!(clip_scope("", None), ClipScope::EveryPane);
        assert_eq!(clip_scope("", Some(0x1234)), ClipScope::EveryPane);
        assert!(clip_applies(ClipScope::EveryPane, 0x1234));
    }

    #[test]
    fn a_clip_whose_window_is_not_known_reaches_no_pane() {
        // A label that does not resolve (a window mid-reload, or just promoted from a pool window):
        // its rects are in another window's client coordinates. Applying them to every pane is how a
        // browser pane in a floating window got a hole cut out of it from another window's overlay
        // (#49748); the clip is refused instead.
        let scope = clip_scope("floating-55ff641e80684ca2ad1df6240445e50f", None);
        assert_eq!(scope, ClipScope::Nothing);
        assert!(!clip_applies(scope, 0x1234));
        assert!(!clip_applies(scope, 0));
    }
}
