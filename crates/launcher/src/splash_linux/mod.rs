// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Session-aware Linux startup splash.
//!
//! The launcher is up in milliseconds; `agentmux-cef` *is* the multi-second cold
//! start (CEF init + GPU channel + page load). This paints the flipping four-block mark
//! over a dark backdrop in that gap — the Linux analogue of `splash.rs` (Win32)
//! and `splash_mac.rs` (Cocoa).
//!
//! The backend is chosen for **centering fidelity**, not to mirror the host's
//! ozone choice: the X11 backend draws an `override_redirect` window it positions
//! itself (centered on the primary monitor) and XWayland honors that, so it
//! centers under both X11 and native-Wayland sessions. A native-Wayland
//! `xdg_toplevel`, by contrast, cannot self-position — Mutter drops small
//! toplevels at the top-left, not centered. XWayland is present in nearly every
//! Wayland session, so we prefer the X11 backend whenever an X server is reachable
//! and fall back to the Wayland backend only when there is no X display at all.
//!
//! Dismiss protocol is the macOS one: `spawn()` sets `AGENTMUX_SPLASH_READY_FILE`
//! (the host inherits it and writes the file on first paint); the splash thread
//! polls for that file and tears down, with a safety timeout for a host that
//! crashes before painting.
//!
//! Spec: docs/specs/SPEC_LINUX_SPLASH_SESSION_AWARE_2026_06_20.md

mod wayland;
mod x11;

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::splash_core::{tally_label, trunc, visible_rows, DetailLayout, RowKind, StageTimeline};
use crate::startup_events::{StartupEvent, StartupStatus};

// ── Shared look (matches splash_mac.rs / splash.rs) ─────────────────────────
/// Opaque dark backdrop RGB(26, 26, 31) = #1A1A1F.
pub(crate) const BG_R: u8 = 0x1A;
pub(crate) const BG_G: u8 = 0x1A;
pub(crate) const BG_B: u8 = 0x1F;
/// Backdrop padding around the brain, in px.
pub(crate) const PADDING: i32 = 28;
/// ~60 fps animation tick.
pub(crate) const FRAME_MS: u64 = 16;
/// Self-dismiss if the host never signals first paint (crash before frame).
const DISMISS_TIMEOUT: Duration = Duration::from_secs(10);
/// Rounded-corner radius for the backdrop (px). Matches splash_mac.rs.
pub(crate) const CORNER_RADIUS_PX: f32 = 16.0;
/// Opacity fade-out duration on dismiss. Matches splash_mac.rs.
pub(crate) const FADE_OUT: Duration = Duration::from_millis(160);

// Darkened window-edge border — SPEC_SPLASH_SCREEN_BORDER_2026_08_25.md.
// Roughly half BG's RGB values, a straightforward "darker than the
// backdrop" reading; not yet confirmed against a real display. Matches
// splash.rs / splash_mac.rs.
pub(crate) const BORDER_R: u8 = 0x0D;
pub(crate) const BORDER_G: u8 = 0x0D;
pub(crate) const BORDER_B: u8 = 0x10;
pub(crate) const BORDER_WIDTH_PX: i32 = 2;

include!(concat!(env!("OUT_DIR"), "/brain_dims.rs")); // pub const BRAIN_W / BRAIN_H (i32)

// ── Stage list band (startup telemetry between brain and footer) ─────────────
/// Muted stage text color — slightly brighter than the footer for readability.
pub(crate) const STAGE_COLOR: [u8; 3] = [0xA0, 0xA0, 0xAA];
/// Vertical padding above the first stage line.
pub(crate) const STAGE_PAD_TOP: i32 = 10;
/// Vertical gap between stage lines.
pub(crate) const STAGE_LINE_GAP: i32 = 4;
/// Maximum number of stage lines shown simultaneously.
pub(crate) const STAGE_MAX_LINES: usize = 4;
/// Height of the stage band.
pub(crate) const STAGE_H: i32 = STAGE_PAD_TOP
    + STAGE_MAX_LINES as i32 * crate::splash_font::GLYPH_H as i32
    + (STAGE_MAX_LINES as i32 - 1) * STAGE_LINE_GAP;
/// Left margin for stage lines (px from card edge).
pub(crate) const STAGE_X: i32 = 20;

// ── Footer (identity strip near the bottom) ─────────────────────────────────
/// Muted footer text color (#8A8A93) on the #1A1A1F backdrop.
pub(crate) const FOOTER_COLOR: [u8; 3] = [0x8A, 0x8A, 0x93];
pub(crate) const FOOTER_PAD_TOP: i32 = 12;
pub(crate) const FOOTER_LINE_GAP: i32 = 3;
pub(crate) const FOOTER_PAD_BOTTOM: i32 = 12;
/// Bottom band height: top pad + 2 glyph rows + inter-line gap + bottom pad.
pub(crate) const FOOTER_H: i32 =
    FOOTER_PAD_TOP + 2 * crate::splash_font::GLYPH_H as i32 + FOOTER_LINE_GAP + FOOTER_PAD_BOTTOM;
/// Full card dimensions: brain + padding, stage band, footer band.
pub(crate) const CARD_W: i32 = BRAIN_W + PADDING * 2;
pub(crate) const CARD_H: i32 = BRAIN_H + PADDING * 2 + STAGE_H + FOOTER_H;

// ── Startup telemetry stage list ─────────────────────────────────────────────
// Row model, event application (with same-tick count-up deferral), and the
// frozen-row finalizer now live in `splash_core`, shared with `splash.rs`
// (Windows) and `splash_mac.rs` (macOS) — see that module's doc comment.
// Only this band's own line-formatting stays here: Linux's tight
// `STAGE_MAX_LINES` (4, vs. the other two platforms' 12) makes the
// mac/Windows "other: Xms" / "total: Xms" reconciliation rows a poor fit —
// they'd frequently crowd out real stage content in a 4-line budget — so
// that part of the mac/Windows parity work is deliberately not ported here;
// see docs/reports/REPORT_SPLASH_SCREEN_ARCHITECTURE_RETHINK_2026_09_14.md.

/// A finished row's end detail: the stage rows are 28 characters wide (`ok `,
/// 18 for the label, 5 for the time and `ms`), so a detail line is that less
/// its three-space indent, and at most two lines of it are shown.
const DETAIL_LAYOUT: DetailLayout = DetailLayout { width: 25, max_lines: 2 };

/// Accumulates startup events and emits rendered text lines for the stage band.
pub(super) struct StageList {
    timeline: StageTimeline,
}

impl StageList {
    pub(super) fn new() -> Self {
        Self { timeline: StageTimeline::new() }
    }

    /// Batch-apply one tick's worth of freshly-drained events. Must be
    /// called with a whole batch, not one event at a time — see
    /// `StageTimeline::apply_tick`'s doc comment: the same-tick count-up
    /// deferral only recognizes a Begin+End pair as "same tick" when both
    /// arrive in the same call.
    pub(super) fn apply_tick(&mut self, fresh: Vec<StartupEvent>) -> bool {
        self.timeline.apply_tick(fresh)
    }

    /// [`StageTimeline::gave_up`] with [`DISMISS_TIMEOUT`].
    pub(super) fn gave_up(&self, started: std::time::Instant) -> bool {
        self.timeline.gave_up(started, std::time::Instant::now(), DISMISS_TIMEOUT)
    }

    /// Call once, at the instant dismiss becomes eligible (fade about to
    /// start), so a row with no matching End — e.g. the host stage if the
    /// splash times out before the host ever reports it — freezes with a
    /// definite outcome instead of staying visually "running" for the rest
    /// of the fade. See `StageTimeline::finalize_running`'s doc comment.
    pub(super) fn finalize_running(&mut self, at: Instant) {
        self.timeline.finalize_running(at);
    }

    /// Up to `STAGE_MAX_LINES` formatted lines for the stage band.
    ///
    /// Row selection — which sub-items are shown in detail, which collapse
    /// into a tally, and which rows survive when the band overflows — is
    /// `splash_core::visible_rows`, shared with the Windows and macOS
    /// renderers. This file owns only the formatting. Before that, this
    /// method showed `subs.last()` and nothing else, so a migration batch
    /// was one ever-changing line with no sense of how far along it was,
    /// and the stage loop stopped at the cap oldest-first, which could hide
    /// the stage actually running.
    pub(super) fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for entry in visible_rows(&self.timeline.stages, STAGE_MAX_LINES, Some(DETAIL_LAYOUT)) {
            match entry.kind {
                RowKind::Stage(s) => {
            let pfx = match &s.done {
                None => ">> ",
                Some((_, status, _)) => match status {
                    StartupStatus::Ok => "ok ",
                    _ => "!! ",
                },
            };
            let ms = match &s.done {
                Some((ms, ..)) => *ms,
                None => s.started_at.elapsed().as_millis() as u64,
            };
            // "ok  Saga recovery       42ms"
            //
            // Truncated to the SAME width as the `{:<N}` padding below, not
            // just an unbounded min-width pad: `label` is `s.label`, a
            // fixed, short, engineer-chosen string, so this rarely bites —
            // but `sub.label` below is a migration's free-text
            // `description()` (since PR #3223, real ones up to 48-90 chars),
            // and this card is only ~29 chars wide at GLYPH_W=10px
            // (CARD_W=312px). An unclamped label pushes the whole duration
            // column off the visible card edge — the label consumes the row
            // before the live duration is even drawn, so the feature this
            // PR adds would be invisible on Linux specifically (codex P2 on
            // #3223). `splash_core::trunc` is the same char-safe truncation
            // Windows/macOS already apply to their own stage/sub labels.
            out.push(format!("{pfx}{:<18}{:>5}ms", trunc(s.label, 18), ms));
                }
                // Collapsed older sub-items. No duration column: the
                // per-item times are exactly what this row stands in for.
                RowKind::SubTally { done, total } => {
                    out.push(format!("   >{:<16}", trunc(&tally_label(done, total), 16)));
                }
                // Why the row above warned or failed. Plain text under it: this
                // band is one colour, and the row's "!!" already says it went wrong.
                RowKind::Detail { text, indented, .. } => {
                    let pad = if indented { "     " } else { "   " };
                    out.push(format!("{pad}{text}"));
                }
                RowKind::Sub(sub) => {
                    let sub_ms = match &sub.done {
                        Some((ms, ..)) => *ms,
                        None => sub.started_at.elapsed().as_millis() as u64,
                    };
                    out.push(format!("   >{:<16}{:>5}ms", trunc(&sub.label, 16), sub_ms));
                }
            }
        }
        out
    }
}

enum Session {
    Wayland,
    X11,
}

/// Pick the splash backend by **centering ability**. The X11 backend self-centers
/// (override-redirect, positioned on the RANDR primary) and XWayland honors that,
/// so prefer it whenever an X server is actually reachable — including under a
/// native-Wayland session, where the Wayland backend can't self-center and Mutter
/// drops the splash top-left. Only with no usable X display do we fall back to the
/// best-effort Wayland backend.
///
/// An explicit `AGENTMUX_OZONE_PLATFORM=x11|wayland` still pins a specific backend
/// (escape hatch / for exercising the Wayland path itself); note that pinning
/// `wayland` re-introduces the top-left placement Mutter gives uncentered toplevels.
fn detect() -> Session {
    match std::env::var("AGENTMUX_OZONE_PLATFORM").ok().as_deref() {
        Some("x11") => return Session::X11,
        Some("wayland") => return Session::Wayland,
        _ => {}
    }
    // Without XAUTHORITY (a login entry, the AppImage binfmt path or an agent
    // shell doesn't get Mutter's cookie, #4011) XWayland refuses us and we'd fall
    // back to the uncentered Wayland splash, so find the cookie first. Called from
    // `spawn()`, where the launcher is still single-threaded.
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        agentmux_common::xauthority::ensure_xauthority();
    }
    // `DISPLAY` being set doesn't prove a server is live (stale env / no
    // XWayland), so probe a real connection — a failed handshake is fast.
    if x11::server_reachable() {
        Session::X11
    } else {
        Session::Wayland
    }
}

/// Minimum on-screen time before the splash is allowed to dismiss, so a fast
/// cold start can't produce a sub-perceptible flash (worse than no splash).
/// Overridable via `AGENTMUX_SPLASH_HOLD_MS` — also handy for eyeballing the
/// splash during testing (e.g. `AGENTMUX_SPLASH_HOLD_MS=3000`).
pub(crate) fn min_hold() -> Duration {
    std::env::var("AGENTMUX_SPLASH_HOLD_MS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_millis(450))
}

/// The seconds the mark has been animating when `elapsed` has passed since the splash appeared, or None when the
/// OS asks for less motion (the mark then rests whole). Read once. Shared by both backends.
pub(crate) fn mark_time(elapsed: Duration) -> Option<f32> {
    static STILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let still = *STILL.get_or_init(crate::logo_flip::os_reduced_motion);
    (!still).then(|| elapsed.as_secs_f32())
}

/// Global fade-out opacity in 0..=1. Returns 1.0 until `fade_start` is set, then
/// ramps linearly to 0.0 over `FADE_OUT`. Shared by both backends.
pub(crate) fn fade_alpha(fade_start: Option<Instant>, now: Instant) -> f32 {
    match fade_start {
        None => 1.0,
        Some(s) => (1.0 - now.duration_since(s).as_secs_f32() / FADE_OUT.as_secs_f32())
            .clamp(0.0, 1.0),
    }
}

/// Rounded-rect coverage (0..=1) at pixel (x, y) for a `w`×`h` rect with corner
/// `radius` (0 = square), anti-aliased over a 1-px band on the corner arcs.
fn corner_coverage(x: i32, y: i32, w: i32, h: i32, radius: f32) -> f32 {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    if radius <= 0.0 {
        // No rounding to compute -- but still bounds-check (x, y) against
        // the w×h rect rather than unconditionally returning 1.0. The old
        // unconditional shortcut was only ever safe because render_frame's
        // one call site always passed in-bounds coordinates by
        // construction (x in 0..w, y in 0..h); the border-band check below
        // calls this a second time with coordinates shifted relative to a
        // SHRUNK inner rect, which are legitimately out-of-bounds for
        // border-band pixels. Under the square X11-fallback path
        // (radius=0, no compositor), inner_radius also clamps to 0
        // (BORDER_WIDTH_PX - BORDER_WIDTH_PX), so without this bounds
        // check interior_t was always 1.0 and the border never rendered
        // at all in that fallback (Codex P2, PR #2804 review).
        return if fx >= 0.0 && fx <= w as f32 && fy >= 0.0 && fy <= h as f32 {
            1.0
        } else {
            0.0
        };
    }
    // Clamp to the corner-arc center; in the straight edges/interior this yields
    // dist 0 → full coverage. Only the four corner boxes produce a nonzero dist.
    let cx = fx.clamp(radius, w as f32 - radius);
    let cy = fy.clamp(radius, h as f32 - radius);
    let dist = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
    if dist <= radius - 0.5 {
        1.0
    } else if dist >= radius + 0.5 {
        0.0
    } else {
        radius + 0.5 - dist
    }
}

/// Composite one frame, **pre-multiplied**, into a 4-byte-per-pixel buffer: the
/// dark backdrop with the centered mark (`mark_t`: seconds into its flip, None at rest), the stage list
/// band, and the footer identity strip — all masked to a `radius`-rounded rect
/// and scaled by the global `window_alpha` (fade-out). Pre-multiplied output is
/// what both X Render compositors and `wl_shm` ARGB8888 expect. `bgr` selects
/// byte order: `true` → B,G,R,A (X11 ARGB / Wayland ARGB8888 on LE), `false` →
/// R,G,B,A. Shared by both backends.
///
/// `radius=0` + `window_alpha=1` yields a fully-opaque square (the X11
/// no-compositor fallback path). `stages` may be empty (no events received).
pub(crate) fn render_frame(
    buf: &mut [u8],
    w: i32,
    h: i32,
    mark_t: Option<f32>,
    window_alpha: f32,
    radius: f32,
    bgr: bool,
    footer: &[String],
    stages: &[String],
) {
    let ox = (w - BRAIN_W) / 2;
    // Center the brain in the brain region (above stage band and footer), not the
    // whole card — otherwise the stage band + footer would push it off-center.
    let oy = (h - FOOTER_H - STAGE_H - BRAIN_H) / 2;
    // The mark on a clear, pre-multiplied BGRA square (logo_flip.rs), blended over the backdrop below. The square has
    // room around the mark for the corners that turn past it.
    let pad = crate::logo_flip::margin_px(BRAIN_W as f32);
    let (mark_w, mark_h) = (BRAIN_W + 2 * pad, BRAIN_H + 2 * pad);
    let mut mark = vec![0u8; (mark_w * mark_h * 4) as usize];
    crate::logo_flip::paint(&mut mark, mark_w, mark_h, pad as f32, pad as f32, BRAIN_W as f32, mark_t.unwrap_or(0.0), mark_t.is_none());
    for y in 0..h {
        for x in 0..w {
            // Backdrop, in RGB.
            let mut rr = BG_R as f32;
            let mut gg = BG_G as f32;
            let mut bb = BG_B as f32;
            // Mark over backdrop (pre-multiplied B, G, R, A).
            let (bx, by) = (x - ox + pad, y - oy + pad);
            if bx >= 0 && bx < mark_w && by >= 0 && by < mark_h {
                let si = ((by * mark_w + bx) * 4) as usize;
                let inv = 1.0 - mark[si + 3] as f32 / 255.0;
                rr = rr * inv + mark[si + 2] as f32;
                gg = gg * inv + mark[si + 1] as f32;
                bb = bb * inv + mark[si] as f32;
            }
            // Darkened border band: blend toward BORDER_* the further a pixel
            // falls outside the shrunk "interior" rect (inset by
            // BORDER_WIDTH_PX on all sides, radius reduced to match) versus
            // the outer rect — same anti-aliased coverage math as the corner
            // rounding itself, just against two nested rects instead of one.
            // The brain only ever occupies well-interior pixels (PADDING=28
            // >> BORDER_WIDTH_PX), so blending the already-brain-composited
            // color here is safe. SPEC_SPLASH_SCREEN_BORDER_2026_08_25.md.
            let outer_cov = corner_coverage(x, y, w, h, radius);
            let inner_radius = (radius - BORDER_WIDTH_PX as f32).max(0.0);
            let inner_cov = corner_coverage(
                x - BORDER_WIDTH_PX,
                y - BORDER_WIDTH_PX,
                w - 2 * BORDER_WIDTH_PX,
                h - 2 * BORDER_WIDTH_PX,
                inner_radius,
            );
            let interior_t = if outer_cov > 0.0 { (inner_cov / outer_cov).clamp(0.0, 1.0) } else { 0.0 };
            rr = BORDER_R as f32 * (1.0 - interior_t) + rr * interior_t;
            gg = BORDER_G as f32 * (1.0 - interior_t) + gg * interior_t;
            bb = BORDER_B as f32 * (1.0 - interior_t) + bb * interior_t;

            // Coverage (rounded corners) × global fade → pre-multiplied alpha.
            let a = outer_cov * window_alpha;
            let di = ((y * w + x) * 4) as usize;
            let (o0, o2) = if bgr { (bb, rr) } else { (rr, bb) };
            buf[di] = (o0 * a) as u8;
            buf[di + 1] = (gg * a) as u8;
            buf[di + 2] = (o2 * a) as u8;
            buf[di + 3] = (a * 255.0) as u8;
        }
    }

    // Stage list: startup telemetry lines above the footer.
    let stage_top = h - FOOTER_H - STAGE_H + STAGE_PAD_TOP;
    for (i, line) in stages.iter().enumerate() {
        let y = stage_top + i as i32 * (crate::splash_font::GLYPH_H as i32 + STAGE_LINE_GAP);
        crate::splash_text::draw_text(buf, w, h, STAGE_X, y, line, STAGE_COLOR, window_alpha, bgr);
    }

    // Footer: muted identity lines in the bottom band (static; fades with the card).
    let footer_top = h - FOOTER_H + FOOTER_PAD_TOP;
    for (i, line) in footer.iter().enumerate() {
        let y = footer_top + i as i32 * (crate::splash_font::GLYPH_H as i32 + FOOTER_LINE_GAP);
        crate::splash_text::draw_text_centered(buf, w, h, y, line, FOOTER_COLOR, window_alpha, bgr);
    }
}

/// Spawn the startup splash. Sets `AGENTMUX_SPLASH_READY_FILE` (inherited by the
/// host, which writes it on first paint) and runs the matching backend on a
/// dedicated thread, so the launcher's main thread continues to start srv + host.
/// The thread self-terminates on first-paint or the safety timeout. Best-effort:
/// any failure (no display, protocol error) just means no splash — the launcher
/// is unaffected.
///
/// `startup_rx` is the receiver end of the startup event bus. The splash thread
/// drains it every animation frame to update the stage list. Pass the receiver
/// from `startup_events::StartupEventSink::new()` created in `main()` before
/// the Tokio runtime is started.
pub fn spawn(startup_rx: Receiver<StartupEvent>) {
    let ready_file =
        std::env::temp_dir().join(format!("agentmux-splash-ready-{}", std::process::id()));
    let _ = std::fs::remove_file(&ready_file);
    // Set before any host is spawned so the host inherits it (same trick as
    // splash_mac.rs). Safe: the launcher is single-threaded at this point.
    std::env::set_var("AGENTMUX_SPLASH_READY_FILE", &ready_file);

    // Footer identity, gathered once and clamped to the card width.
    let info = crate::splash_info::SplashInfo::gather_and_log("start");
    let max_chars = ((CARD_W - 24) / crate::splash_font::GLYPH_W as i32).max(8) as usize;
    let footer = info.footer_lines(max_chars);

    match detect() {
        Session::X11 => {
            std::thread::Builder::new()
                .name("agentmux-splash".into())
                .spawn(move || {
                    if let Err(e) = x11::run(&ready_file, footer, startup_rx) {
                        eprintln!("[splash] x11 backend disabled: {e}");
                    }
                })
                .ok();
        }
        Session::Wayland => {
            std::thread::Builder::new()
                .name("agentmux-splash".into())
                .spawn(move || {
                    if let Err(e) = wayland::run(&ready_file, footer, startup_rx) {
                        eprintln!("[splash] wayland backend disabled: {e}");
                    }
                })
                .ok();
        }
    }
}
