// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The loading animation of the four-block mark, drawn in software for the launcher's native splash and its
//! "Updating" window: the same motion as the app's loading mark and the startup splash (index.html), from the
//! same stops.
//!
//! Each block turns on its own axis in perspective: a short counter-turn first, the whole turn, a little
//! overshoot, then it settles. While it turns it is a thin box, each face in its own fixed shade; at rest only its
//! front shows, which is the flat logo. `logo_flip_table.rs` is generated from `scripts/gen-logo-flip.mjs` (a test there
//! keeps it in step), so the three drawings cannot drift apart. This file is the part the browser does for the
//! other two: easing, the `rotate3d` and `perspective` maths, leaving out the faces turned away, and filling the
//! others.
//!
//! The drawing is a scanline fill with four sub-scanlines per pixel row and exact horizontal coverage, so an edge is
//! smooth and a frame costs a few thousand operations, not a rasterised image. A frame fills at most twelve faces, and
//! under them a slice for each turning box.

#[path = "logo_flip_table.rs"]
mod table;

use table::{CYCLE_S, DEPTH, FACE_RGB, MARK_RECTS, MARK_UNITS};
use table::{Block, BLOCKS, PERSPECTIVE};

/// The easing of the settle at the end of a block's spin (CSS `ease-out`).
const EASE_OUT: [f32; 4] = [0.0, 0.0, 0.58, 1.0];

/// Sub-scanlines per pixel row.
const SUB_ROWS: usize = 4;

/// The corners of a box's faces, each as -1 or 1 of half its width, height and depth, the faces in `FACE_RGB`'s order:
/// front, back, top, bottom, left, right. They go round so that a face turned to the eye has a positive area on screen.
const FACES: [[[f32; 3]; 4]; 6] = [
    [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]],
    [[1.0, -1.0, -1.0], [-1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [1.0, 1.0, -1.0]],
    [[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0]],
    [[-1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, -1.0], [-1.0, 1.0, -1.0]],
    [[-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0], [-1.0, 1.0, -1.0]],
    [[1.0, -1.0, 1.0], [1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]],
];

/// The slice at half depth inside a turning box, given to `faces`' caller as one face past the six. Each face is
/// antialiased on its own, so two that only meet would let the card through along the join; the slice fills it.
pub const SLICE: usize = FACES.len();
const SLICE_CORNERS: [[f32; 3]; 4] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]];
/// The slice takes the top's shade.
const SLICE_RGB: [u8; 3] = FACE_RGB[2];

/// A face on screen: four corners, going round.
pub type Quad = [(f32, f32); 4];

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

/// Twice the area of `q`, positive when its corners go round as the eye sees a face turned to it.
fn winding(q: &Quad) -> f32 {
    (0..4).map(|i| q[i].0 * q[(i + 1) % 4].1 - q[(i + 1) % 4].0 * q[i].1).sum()
}

/// Where the faces of the box on `rect` land, in the mark's units, after it turns `deg` about `axis` through its
/// centre, in perspective: while it turns, `SLICE` first; then each face turned to the eye, with its place in `FACES`.
/// The box's front is on the mark's own plane, so at rest it is `rect` itself. The same maths as the CSS
/// `perspective translateZ(-d/2) rotate3d translateZ(d/2)`.
fn box_faces(rect: [f32; 4], axis: [f32; 3], deg: f32, mut draw: impl FnMut(usize, Quad)) {
    let [x, y, w, h] = rect;
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let (hw, hh, hd) = (w * 0.5, h * 0.5, DEPTH * 0.5);
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let k = [axis[0] / len, axis[1] / len, axis[2] / len];
    let (sin, cos) = deg.to_radians().sin_cos();
    let corner = |[sx, sy, sz]: [f32; 3]| {
        // Rodrigues' rotation of the corner, taken from the box's centre, about k.
        let p = [sx * hw, sy * hh, sz * hd];
        let dot = k[0] * p[0] + k[1] * p[1] + k[2] * p[2];
        let cross = [k[1] * p[2] - k[2] * p[1], k[2] * p[0] - k[0] * p[2], k[0] * p[1] - k[1] * p[0]];
        let turned: [f32; 3] = std::array::from_fn(|i| p[i] * cos + cross[i] * sin + k[i] * dot * (1.0 - cos));
        // The centre is half a depth behind the front face.
        let w = 1.0 - (turned[2] - hd) / PERSPECTIVE;
        (cx + turned[0] / w, cy + turned[1] / w)
    };
    // At rest no two faces meet on screen: the front alone is drawn.
    let turned_by = deg.rem_euclid(360.0);
    if turned_by > 0.01 && turned_by < 359.99 {
        draw(SLICE, SLICE_CORNERS.map(corner));
    }
    for (face, corners) in FACES.iter().enumerate() {
        let quad = corners.map(corner);
        if winding(&quad) > 1e-3 {
            draw(face, quad);
        }
    }
}

/// The faces to draw `elapsed_s` seconds into the animation (it loops), or at rest when `still`: the block, the face's
/// place in `FACE_RGB` and its corners in the mark's units, block after block.
pub fn faces(elapsed_s: f32, still: bool, mut draw: impl FnMut(usize, usize, Quad)) {
    let phase = if still { 1.0 } else { (elapsed_s.max(0.0) % CYCLE_S) / CYCLE_S };
    for (i, b) in BLOCKS.iter().enumerate() {
        let deg = if still { 0.0 } else { angle(b, phase) };
        box_faces(MARK_RECTS[i], b.axis, deg, |face, quad| draw(i, face, quad));
    }
}

/// The room, in the mark's units, that a painted buffer keeps around the mark: a corner turning in perspective goes
/// past the mark's own square (by 9 units at the bottom of the lower right block). Windows paints into the whole window.
#[cfg(any(not(windows), test))]
pub const MARGIN_UNITS: f32 = 16.0;

/// `MARGIN_UNITS` in whole pixels around a mark `size` pixels across.
#[cfg(not(windows))]
pub fn margin_px(size: f32) -> i32 {
    (size * MARGIN_UNITS / MARK_UNITS).ceil() as i32
}

/// Paint the mark over the pre-multiplied BGRA pixels in `buf` (`buf_w` by `buf_h`): its top left at `(left, top)`,
/// `size` pixels across, `elapsed_s` seconds into the animation, or at rest when `still`.
pub fn paint(buf: &mut [u8], buf_w: i32, buf_h: i32, left: f32, top: f32, size: f32, elapsed_s: f32, still: bool) {
    let scale = size / MARK_UNITS;
    // One row of coverage, reused by every face.
    let mut coverage = Vec::with_capacity(buf_w.max(0) as usize);
    faces(elapsed_s, still, |_, face, quad| {
        let pts = quad.map(|(x, y)| (left + x * scale, top + y * scale));
        let [r, g, b] = if face == SLICE { SLICE_RGB } else { FACE_RGB[face] };
        fill_convex(buf, buf_w, buf_h, &pts, [b, g, r], &mut coverage);
    });
}

/// Fill a convex quadrilateral with `bgr` over the pre-multiplied BGRA pixels in `buf`.
fn fill_convex(buf: &mut [u8], buf_w: i32, buf_h: i32, pts: &Quad, bgr: [u8; 3], coverage: &mut Vec<f32>) {
    let min_y = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let max_y = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil().min(buf_h as f32) as i32;
    let min_x = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let max_x = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil().min(buf_w as f32) as i32;
    if min_y >= max_y || min_x >= max_x || (buf_w as usize) * (buf_h as usize) * 4 > buf.len() {
        return;
    }
    coverage.clear();
    coverage.resize((max_x - min_x) as usize, 0.0);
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

    /// Every face drawn at one moment: block, face, corners.
    fn drawn(elapsed_s: f32, still: bool) -> Vec<(usize, usize, Quad)> {
        let mut out = Vec::new();
        faces(elapsed_s, still, |block, face, quad| out.push((block, face, quad)));
        out
    }

    fn same(a: &[(usize, usize, Quad)], b: &[(usize, usize, Quad)]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && a.1 == b.1 && a.2.iter().zip(b.2.iter()).all(|(p, q)| near(*p, *q)))
    }

    #[test]
    fn the_mark_rests_whole_at_the_start_and_the_end_of_every_cycle() {
        let rest = drawn(0.0, true);
        // At rest only the fronts show, each block's own rectangle: the flat logo, with no side to be seen.
        assert_eq!(rest.len(), MARK_RECTS.len());
        for (i, rect) in MARK_RECTS.iter().enumerate() {
            let [x, y, w, h] = *rect;
            let (block, face, quad) = rest[i];
            assert_eq!((block, face), (i, 0));
            assert!(near(quad[0], (x, y)) && near(quad[1], (x + w, y)) && near(quad[2], (x + w, y + h)) && near(quad[3], (x, y + h)));
        }
        for t in [0.0, CYCLE_S - 0.0001] {
            assert!(same(&drawn(t, false), &rest), "at {t} s the blocks are whole");
        }
    }

    #[test]
    fn the_blocks_turn_in_between_and_loop() {
        assert!(!same(&drawn(CYCLE_S * 0.35, false), &drawn(0.0, true)));
        // The animation loops: one cycle later is the same frame.
        assert!(same(&drawn(0.4, false), &drawn(0.4 + CYCLE_S, false)));
    }

    #[test]
    fn a_turning_block_shows_the_sides_its_axis_allows_and_no_more() {
        let mut seen = [[false; 6]; 4];
        for i in 0..300 {
            let mut of_block = [0; 4];
            for (block, face, _) in drawn(CYCLE_S * i as f32 / 300.0, false).into_iter().filter(|f| f.1 != SLICE) {
                seen[block][face] = true;
                of_block[block] += 1;
            }
            assert!(of_block.iter().all(|n| (1..=3).contains(n)), "a box shows one to three faces, not {of_block:?}");
        }
        // Front, back, top, bottom, left, right. The first block turns on x, the second on y, the small ones on both.
        assert_eq!(seen[0], [true, true, true, true, false, false]);
        assert_eq!(seen[1], [true, true, false, false, true, true]);
        assert_eq!(seen[2], [true; 6]);
        assert_eq!(seen[3], [true; 6]);
    }

    #[test]
    fn a_turning_box_has_its_slice_drawn_under_its_faces() {
        let frame = drawn(CYCLE_S * 0.35, false);
        for block in 0..MARK_RECTS.len() {
            let of_block: Vec<usize> = frame.iter().filter(|f| f.0 == block).map(|f| f.1).collect();
            assert_eq!(of_block.iter().filter(|&&face| face == SLICE).count(), usize::from(of_block.len() > 1));
            if of_block.len() > 1 {
                assert_eq!(of_block[0], SLICE, "drawn first, so every face covers it: {of_block:?}");
            }
        }
        assert!(drawn(0.0, true).iter().all(|f| f.1 != SLICE));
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

    #[test]
    fn no_corner_leaves_the_mark_and_the_room_kept_around_it() {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..1500 {
            faces(CYCLE_S * i as f32 / 1500.0, false, |_, _, quad| {
                for (x, y) in quad {
                    lo = lo.min(x).min(y);
                    hi = hi.max(x).max(y);
                }
            });
        }
        assert!(lo >= -MARGIN_UNITS && hi <= MARK_UNITS + MARGIN_UNITS, "the corners reach from {lo} to {hi}");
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
        let [r, g, b] = FACE_RGB[0];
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
