// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The loading animation of the four-block mark, drawn in software for the launcher's native splash and its
//! "Updating" window: the same motion as the app's loading mark and the startup splash (index.html), from the
//! same stops.
//!
//! Each block turns on its own axis in perspective: a short counter-turn first, the whole turn, a little
//! overshoot, then it settles. `logo_flip_table.rs` is generated from `scripts/gen-logo-flip.mjs` (a test there
//! keeps it in step), so the three drawings cannot drift apart. This file is the part the browser does for the
//! other two: easing, the `rotate3d` and `perspective` maths, and filling the projected block.
//!
//! The drawing is a scanline fill with four sub-scanlines per pixel row and exact horizontal coverage, so an edge is
//! smooth and a frame costs a few thousand operations, not a rasterised image.

#[path = "logo_flip_table.rs"]
mod table;

use table::{CYCLE_S, MARK_RECTS, MARK_RGB, MARK_UNITS};
use table::{Block, BLOCKS, PERSPECTIVE};

/// The easing of the settle at the end of a block's spin (CSS `ease-out`).
const EASE_OUT: [f32; 4] = [0.0, 0.0, 0.58, 1.0];

/// Sub-scanlines per pixel row.
const SUB_ROWS: usize = 4;

/// The y of CSS's `cubic-bezier(x1, y1, x2, y2)` at progress `x` (0 to 1).
fn cubic_bezier(e: [f32; 4], x: f32) -> f32 {
    let [x1, y1, x2, y2] = e;
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;
    let sample_x = |t: f32| ((ax * t + bx) * t + cx) * t;
    let sample_y = |t: f32| ((ay * t + by) * t + cy) * t;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if sample_x(mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample_y((lo + hi) * 0.5)
}

fn lerp(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}

/// Block `b`'s angle in degrees at `phase`, a fraction of the cycle (0 to 1): the keyframes of
/// `scripts/gen-logo-flip.mjs`. Rest is `b.turn`, a whole number of turns.
fn angle(b: &Block, phase: f32) -> f32 {
    let part = |from: f32, to: f32| ((phase - from) / (to - from)).clamp(0.0, 1.0);
    if phase <= b.t0 {
        0.0
    } else if phase < b.t1 {
        lerp(0.0, -b.wind, cubic_bezier(b.ease_wind, part(b.t0, b.t1)))
    } else if phase < b.t2 {
        lerp(-b.wind, b.turn + b.over, cubic_bezier(b.ease_spin, part(b.t1, b.t2)))
    } else if phase < b.t3 {
        lerp(b.turn + b.over, b.turn, cubic_bezier(EASE_OUT, part(b.t2, b.t3)))
    } else {
        b.turn
    }
}

/// The four corners (top left, top right, bottom right, bottom left) of `rect` in the mark's units, after
/// `perspective(PERSPECTIVE) rotate3d(axis, deg)` about its centre.
fn projected(rect: [f32; 4], axis: [f32; 3], deg: f32) -> [(f32, f32); 4] {
    let [x, y, w, h] = rect;
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let k = [axis[0] / len, axis[1] / len, axis[2] / len];
    let (sin, cos) = deg.to_radians().sin_cos();
    let corner = |px: f32, py: f32| {
        // Rodrigues' rotation of (px, py, 0) about k.
        let dot = k[0] * px + k[1] * py;
        let cross = [-k[2] * py, k[2] * px, k[0] * py - k[1] * px];
        let rx = px * cos + cross[0] * sin + k[0] * dot * (1.0 - cos);
        let ry = py * cos + cross[1] * sin + k[1] * dot * (1.0 - cos);
        let rz = cross[2] * sin + k[2] * dot * (1.0 - cos);
        let w = 1.0 - rz / PERSPECTIVE;
        (cx + rx / w, cy + ry / w)
    };
    let (hw, hh) = (w * 0.5, h * 0.5);
    [corner(-hw, -hh), corner(hw, -hh), corner(hw, hh), corner(-hw, hh)]
}

/// The four blocks' corners in the mark's units, `elapsed_s` seconds into the animation (it loops), or at rest
/// when `still`.
pub fn quads(elapsed_s: f32, still: bool) -> [[(f32, f32); 4]; 4] {
    let phase = if still { 1.0 } else { (elapsed_s.max(0.0) % CYCLE_S) / CYCLE_S };
    let mut out = [[(0.0, 0.0); 4]; 4];
    for (i, b) in BLOCKS.iter().enumerate() {
        out[i] = projected(MARK_RECTS[i], b.axis, if still { 0.0 } else { angle(b, phase) });
    }
    out
}

/// Paint the mark over the pre-multiplied BGRA pixels in `buf` (`buf_w` by `buf_h`): its top left at `(left, top)`,
/// `size` pixels across, `elapsed_s` seconds into the animation, or at rest when `still`.
pub fn paint(buf: &mut [u8], buf_w: i32, buf_h: i32, left: f32, top: f32, size: f32, elapsed_s: f32, still: bool) {
    let scale = size / MARK_UNITS;
    let [r, g, b] = MARK_RGB;
    for quad in quads(elapsed_s, still) {
        let pts = quad.map(|(x, y)| (left + x * scale, top + y * scale));
        fill_convex(buf, buf_w, buf_h, &pts, [b, g, r]);
    }
}

/// Fill a convex quadrilateral with `bgr` over the pre-multiplied BGRA pixels in `buf`.
fn fill_convex(buf: &mut [u8], buf_w: i32, buf_h: i32, pts: &[(f32, f32); 4], bgr: [u8; 3]) {
    let min_y = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let max_y = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil().min(buf_h as f32) as i32;
    let min_x = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let max_x = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil().min(buf_w as f32) as i32;
    if min_y >= max_y || min_x >= max_x || (buf_w as usize) * (buf_h as usize) * 4 > buf.len() {
        return;
    }
    let mut coverage = vec![0.0f32; (max_x - min_x) as usize];
    for row in min_y..max_y {
        coverage.iter_mut().for_each(|c| *c = 0.0);
        let mut any = false;
        for sub in 0..SUB_ROWS {
            let y = row as f32 + (sub as f32 + 0.5) / SUB_ROWS as f32;
            // Where the horizontal line meets the quad: the extremes of its crossings with the four edges.
            let (mut xl, mut xr) = (f32::MAX, f32::MIN);
            for i in 0..4 {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % 4];
                if (y0 <= y && y < y1) || (y1 <= y && y < y0) {
                    let x = x0 + (y - y0) / (y1 - y0) * (x1 - x0);
                    xl = xl.min(x);
                    xr = xr.max(x);
                }
            }
            if xl >= xr {
                continue;
            }
            let (xl, xr) = (xl.max(min_x as f32), xr.min(max_x as f32));
            let mut px = xl.floor() as i32;
            while (px as f32) < xr {
                let overlap = (xr.min(px as f32 + 1.0) - xl.max(px as f32)).max(0.0);
                if overlap > 0.0 {
                    coverage[(px - min_x) as usize] += overlap / SUB_ROWS as f32;
                    any = true;
                }
                px += 1;
            }
        }
        if !any {
            continue;
        }
        for (i, c) in coverage.iter().enumerate() {
            if *c <= 0.0 {
                continue;
            }
            let a = c.min(1.0);
            let at = ((row * buf_w + min_x + i as i32) * 4) as usize;
            let inv = 1.0 - a;
            for (k, ch) in bgr.iter().enumerate() {
                buf[at + k] = (*ch as f32 * a + buf[at + k] as f32 * inv + 0.5).min(255.0) as u8;
            }
            buf[at + 3] = (255.0 * a + buf[at + 3] as f32 * inv + 0.5).min(255.0) as u8;
        }
    }
}

/// Whether the OS asks for less motion (Windows "Animation effects" off, a GTK desktop's animations off): the
/// mark then rests whole instead of turning. macOS answers in `splash_mac` (it has the Objective-C calls).
#[cfg(windows)]
pub fn os_reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut enabled: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL through the pointer.
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut enabled as *mut i32 as *mut core::ffi::c_void, 0) };
    ok != 0 && enabled == 0
}

/// See the Windows version. A GTK desktop keeps the setting in `settings.ini` (`gtk-enable-animations`).
#[cfg(target_os = "linux")]
pub fn os_reduced_motion() -> bool {
    let Some(home) = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config"))) else {
        return false;
    };
    ["gtk-4.0", "gtk-3.0"].iter().any(|dir| {
        std::fs::read_to_string(home.join(dir).join("settings.ini")).is_ok_and(|s| gtk_animations_off(&s))
    })
}

/// Whether a GTK `settings.ini` turns animations off.
#[cfg(any(target_os = "linux", test))]
fn gtk_animations_off(ini: &str) -> bool {
    ini.lines().any(|l| {
        let l = l.trim();
        l.strip_prefix("gtk-enable-animations")
            .and_then(|rest| rest.trim_start().strip_prefix('='))
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "0"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn the_mark_rests_whole_at_the_start_and_the_end_of_every_cycle() {
        let rest = quads(0.0, true);
        for (i, rect) in MARK_RECTS.iter().enumerate() {
            // At rest each block is its own rectangle.
            let [x, y, w, h] = *rect;
            assert!(near(rest[i][0], (x, y)) && near(rest[i][2], (x + w, y + h)));
        }
        for t in [0.0, CYCLE_S - 0.0001] {
            for (a, b) in quads(t, false).iter().zip(rest.iter()) {
                for (p, q) in a.iter().zip(b.iter()) {
                    assert!(near(*p, *q), "at {t} s the blocks are whole");
                }
            }
        }
    }

    #[test]
    fn the_blocks_turn_in_between_and_loop() {
        let mid = quads(CYCLE_S * 0.35, false);
        let rest = quads(0.0, true);
        assert!(mid.iter().zip(rest.iter()).any(|(a, b)| a.iter().zip(b.iter()).any(|(p, q)| !near(*p, *q))));
        // The animation loops: one cycle later is the same frame.
        for (a, b) in quads(0.4, false).iter().zip(quads(0.4 + CYCLE_S, false).iter()) {
            for (p, q) in a.iter().zip(b.iter()) {
                assert!(near(*p, *q));
            }
        }
    }

    #[test]
    fn every_block_ends_as_it_began_and_the_easing_is_monotone_in_its_ends() {
        for b in BLOCKS.iter() {
            assert!((angle(b, 0.0)).abs() < 1e-3);
            assert!((angle(b, 1.0) - b.turn).abs() < 1e-3);
            assert!((angle(b, b.t1) + b.wind).abs() < 0.05, "the wind-up reaches its counter-turn");
            assert!((angle(b, b.t2) - (b.turn + b.over)).abs() < 0.05, "the spin reaches its overshoot");
        }
        assert!((cubic_bezier([0.3, 0.0, 0.6, 1.0], 0.0)).abs() < 1e-4);
        assert!((cubic_bezier([0.3, 0.0, 0.6, 1.0], 1.0) - 1.0).abs() < 1e-4);
    }

    fn frame(elapsed_s: f32, still: bool) -> Vec<u8> {
        // An opaque dark card, as the splash has.
        let mut buf = [0x1Fu8, 0x1A, 0x1A, 0xFF].repeat(256 * 256);
        paint(&mut buf, 256, 256, 0.0, 0.0, 256.0, elapsed_s, still);
        buf
    }

    #[test]
    fn a_still_frame_is_the_mark_in_its_colour_with_the_card_around_it() {
        let buf = frame(0.0, true);
        let px = |x: usize, y: usize| &buf[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4];
        let [r, g, b] = MARK_RGB;
        // The middle of the top bar (units 256, 96 of 512) is the mark's colour, full strength.
        assert_eq!(px(128, 48), &[b, g, r, 0xFF]);
        // The gap between the top bar and the lower blocks (unit y 176 of 512) is the card.
        assert_eq!(px(128, 88), &[0x1F, 0x1A, 0x1A, 0xFF]);
        // A corner of the frame is the card.
        assert_eq!(px(0, 0), &[0x1F, 0x1A, 0x1A, 0xFF]);
    }

    #[test]
    fn a_turning_frame_differs_from_the_resting_one_and_the_frames_differ_from_each_other() {
        let rest = frame(0.0, true);
        let a = frame(0.3, false);
        let b = frame(0.6, false);
        assert_ne!(a, rest);
        assert_ne!(a, b);
        // A reduced-motion splash does not move: the same still frame whatever the time.
        assert_eq!(frame(0.3, true), frame(1.1, true));
    }

    #[test]
    fn painting_stays_inside_the_buffer_whatever_the_pose() {
        for i in 0..40 {
            let mut buf = vec![0u8; 100 * 60 * 4];
            // The mark half off the buffer's edge, and larger than it.
            paint(&mut buf, 100, 60, -30.0, -20.0, 200.0, i as f32 * 0.07, false);
            paint(&mut buf, 100, 60, 80.0, 40.0, 64.0, i as f32 * 0.07, false);
        }
    }

    #[test]
    fn a_gtk_settings_file_that_turns_animations_off_is_read() {
        assert!(gtk_animations_off("[Settings]\ngtk-enable-animations=false\n"));
        assert!(gtk_animations_off("[Settings]\n  gtk-enable-animations = 0 \n"));
        assert!(!gtk_animations_off("[Settings]\ngtk-enable-animations=true\n"));
        assert!(!gtk_animations_off("[Settings]\ngtk-theme-name=Adwaita\n"));
    }
}
