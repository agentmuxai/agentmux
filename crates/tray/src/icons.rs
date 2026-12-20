// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Icon assets and pixel helpers shared by the tray backends.

use crate::IconSource;

/// Brand mark used for the Linux pixmap and the Windows attention badge.
pub const BRAND_150_PNG: &[u8] = include_bytes!("../../../assets/favicon-150x150.png");
/// Brand mark used by the Linux StatusNotifier pixmap.
pub const BRAND_71_PNG: &[u8] = include_bytes!("../../../assets/favicon-71x71.png");
/// macOS menu-bar template glyph (36x36, alpha mask).
pub const MENUBAR_TEMPLATE_PNG: &[u8] = include_bytes!("../resources/menubar-template.png");

/// Decode a PNG that must already be 8-bit RGBA. No colour-space
/// transformations are requested: the asset is produced in that exact form,
/// and anything else is a build-input mistake worth failing loudly on.
pub fn decode_rgba8(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| format!("png header: {}", e))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "png output size overflow".to_string())?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("png frame: {}", e))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(format!(
            "expected RGBA8, got {:?}/{:?}",
            info.color_type, info.bit_depth
        ));
    }
    buf.truncate(info.buffer_size());
    Ok((buf, info.width, info.height))
}

/// Decode `png_bytes` and box-downscale it to `size`² RGBA8. `None` on any decode failure.
fn scaled_rgba(png_bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (sw, sh) = (info.width as usize, info.height as usize);
    let chans = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::GrayscaleAlpha => 2,
        _ => return None,
    };
    let n = size as usize;
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            // Box filter over the source rectangle this pixel covers.
            let (x0, x1) = (x * sw / n, ((x + 1) * sw / n).max(x * sw / n + 1));
            let (y0, y1) = (y * sh / n, ((y + 1) * sh / n).max(y * sh / n + 1));
            let mut acc = [0u32; 4];
            let mut cnt = 0u32;
            for sy in y0..y1.min(sh) {
                for sx in x0..x1.min(sw) {
                    let i = (sy * sw + sx) * chans;
                    let px = if chans == 4 {
                        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
                    } else {
                        [buf[i], buf[i], buf[i], buf[i + 1]]
                    };
                    for c in 0..4 {
                        acc[c] += px[c] as u32;
                    }
                    cnt += 1;
                }
            }
            let o = (y * n + x) * 4;
            for c in 0..4 {
                out[o + c] = (acc[c] / cnt.max(1)) as u8;
            }
        }
    }
    Some(out)
}

/// Decode `png_bytes`, box-downscale to `size`², and paint the attention dot
/// (bottom-right, ~size/4 radius, 1px dark ring). `None` on any decode failure.
pub fn badge_rgba(png_bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut out = scaled_rgba(png_bytes, size)?;
    let n = size as usize;
    // Dot: centre in the bottom-right, radius ~ size/4, 1px dark ring.
    let r = (n as f32) * 0.26;
    let (cx, cy) = (n as f32 - r - 0.5, n as f32 - r - 0.5);
    for y in 0..n {
        for x in 0..n {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let o = (y * n + x) * 4;
            if d <= r - 1.0 {
                out[o..o + 4].copy_from_slice(&[0xFF, 0x8A, 0x00, 0xFF]);
            } else if d <= r {
                out[o..o + 4].copy_from_slice(&[0x1A, 0x1A, 0x1A, 0xFF]);
            }
        }
    }
    Some(out)
}

/// The Headless badge's accent colour: the same brand orange the attention dot uses, as an opaque
/// square in the bottom-right corner so the Headless icon and the desktop icon are told apart
/// without hovering (`SPEC_HEADLESS_TRAY_2026_12_19.md` §3).
const HEADLESS_BADGE: [u8; 4] = [0xFF, 0x8A, 0x00, 0xFF];
const HEADLESS_BADGE_EDGE: [u8; 4] = [0x1A, 0x1A, 0x1A, 0xFF];

/// Decode `png_bytes`, box-downscale to `size`², and paint the Headless corner square (accent fill,
/// 1px dark top/left edge). `None` on any decode failure.
pub fn headless_badge_rgba(png_bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut out = scaled_rgba(png_bytes, size)?;
    let n = size as usize;
    if n < 4 {
        return Some(out);
    }
    let side = ((n as f32) * 0.34).round().clamp(4.0, (n / 2) as f32) as usize;
    let (x0, y0) = (n - side, n - side);
    for y in y0..n {
        for x in x0..n {
            let o = (y * n + x) * 4;
            let edge = x == x0 || y == y0;
            out[o..o + 4].copy_from_slice(if edge { &HEADLESS_BADGE_EDGE } else { &HEADLESS_BADGE });
        }
    }
    Some(out)
}

/// Add the opaque Headless corner square to a monochrome template glyph's alpha mask (macOS keeps
/// it a template image, so only the shape is added).
pub fn template_with_headless_badge(mut rgba: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return rgba;
    }
    let side = ((w.max(h) as f32) * 0.26).round().clamp(4.0, (w.min(h) / 2) as f32) as usize;
    let (x0, y0) = (w.saturating_sub(side), h.saturating_sub(side));
    for y in y0..h {
        for x in x0..w {
            let o = (y * w + x) * 4;
            rgba[o + 3] = 0xFF;
        }
    }
    rgba
}

/// The macOS Headless menu-bar source: the embedded template glyph plus the Headless corner shape.
pub fn menubar_template_headless_source() -> IconSource {
    match decode_rgba8(MENUBAR_TEMPLATE_PNG) {
        Ok((rgba, width, height)) => {
            let rgba = template_with_headless_badge(rgba, width, height);
            IconSource::Rgba { rgba, width, height, template: true }
        }
        Err(_) => IconSource::Rgba {
            rgba: fallback_rgba([0, 0, 0, 0xFF]),
            width: 16,
            height: 16,
            template: true,
        },
    }
}

/// The Linux Headless source: the embedded 71x71 mark with the Headless corner square.
pub fn linux_headless_source() -> IconSource {
    match headless_badge_rgba(BRAND_71_PNG, 71) {
        Some(rgba) => IconSource::Rgba { rgba, width: 71, height: 71, template: false },
        None => IconSource::Rgba {
            rgba: fallback_rgba([0xFF, 0x6B, 0x00, 0xFF]),
            width: 16,
            height: 16,
            template: false,
        },
    }
}

/// The Windows Headless icon: the brand mark at the system small-icon size with the corner square.
pub fn windows_headless_source() -> Option<IconSource> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
        let rgba = headless_badge_rgba(BRAND_150_PNG, size)?;
        Some(IconSource::Rgba { rgba, width: size, height: size, template: false })
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// The Headless tray icon for this platform (desktop mark plus the Headless corner badge).
pub fn headless_source() -> IconSource {
    #[cfg(target_os = "windows")]
    {
        if let Some(src) = windows_headless_source() {
            return src;
        }
        let size = 16u32;
        return match headless_badge_rgba(BRAND_150_PNG, size) {
            Some(rgba) => IconSource::Rgba { rgba, width: size, height: size, template: false },
            None => IconSource::Rgba {
                rgba: fallback_rgba([0xFF, 0x6B, 0x00, 0xFF]),
                width: 16,
                height: 16,
                template: false,
            },
        };
    }
    #[cfg(target_os = "macos")]
    {
        menubar_template_headless_source()
    }
    #[cfg(target_os = "linux")]
    {
        linux_headless_source()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        linux_headless_source()
    }
}

/// RGBA → ARGB (big-endian), as the SNI `IconPixmap` property wants.
pub fn rgba_to_argb(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        out.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    out
}

/// A solid square fallback (obviously not the brand mark).
pub fn fallback_rgba(color: [u8; 4]) -> Vec<u8> {
    const S: usize = 16;
    let mut rgba = Vec::with_capacity(S * S * 4);
    for y in 0..S {
        for x in 0..S {
            let corner = (x < 2 || x >= S - 2) && (y < 2 || y >= S - 2);
            if corner {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                rgba.extend_from_slice(&color);
            }
        }
    }
    rgba
}

/// The macOS menu-bar source: the embedded template glyph.
pub fn menubar_template_source() -> IconSource {
    match decode_rgba8(MENUBAR_TEMPLATE_PNG) {
        Ok((rgba, width, height)) => IconSource::Rgba { rgba, width, height, template: true },
        Err(_) => IconSource::Rgba {
            rgba: fallback_rgba([0, 0, 0, 0xFF]),
            width: 16,
            height: 16,
            template: true,
        },
    }
}

/// The Linux brand source: the embedded 71x71 mark.
pub fn linux_brand_source() -> IconSource {
    match decode_rgba8(BRAND_71_PNG) {
        Ok((rgba, width, height)) => IconSource::Rgba { rgba, width, height, template: false },
        Err(_) => IconSource::Rgba {
            rgba: fallback_rgba([0xFF, 0x6B, 0x00, 0xFF]),
            width: 16,
            height: 16,
            template: false,
        },
    }
}

/// Resource ordinal of the brand icon inside the Windows exe (`build.rs`
/// embeds `agentmux.ico` as ordinal 1).
pub const BRAND_ICON_ORDINAL: u16 = 1;

/// The Windows brand icon: the exe's embedded icon resource (ordinal 1).
pub fn windows_brand_source() -> IconSource {
    IconSource::Resource { ordinal: BRAND_ICON_ORDINAL }
}

/// The Windows attention icon: brand mark with the orange dot at the system
/// small-icon size.
pub fn windows_attention_source() -> Option<IconSource> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
        let rgba = badge_rgba(BRAND_150_PNG, size)?;
        Some(IconSource::Rgba { rgba, width: size, height: size, template: false })
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_decodes_scales_and_paints_the_dot() {
        for size in [16u32, 20, 24, 32] {
            let px = badge_rgba(BRAND_150_PNG, size).expect("decodes");
            assert_eq!(px.len(), (size * size * 4) as usize);
            let n = size as usize;
            let (x, y) = (n - 1 - n / 5, n - 1 - n / 5);
            let o = (y * n + x) * 4;
            assert_eq!(&px[o..o + 4], &[0xFF, 0x8A, 0x00, 0xFF], "size {size}");
        }
    }

    #[test]
    fn headless_badge_paints_an_opaque_square_in_the_corner() {
        for size in [16u32, 20, 24, 32, 71] {
            let px = headless_badge_rgba(BRAND_71_PNG, size).expect("decodes");
            assert_eq!(px.len(), (size * size * 4) as usize);
            let n = size as usize;
            // A pixel inside the square (one in from the top/left edge of the square) is the accent.
            let side = ((n as f32) * 0.34).round().clamp(4.0, (n / 2) as f32) as usize;
            let (x, y) = (n - side + 1, n - side + 1);
            let o = (y * n + x) * 4;
            assert_eq!(&px[o..o + 4], &HEADLESS_BADGE, "size {size}");
            // The square's top-left corner is the dark edge, and the opposite corner is untouched brand mark.
            let o = ((n - side) * n + (n - side)) * 4;
            assert_eq!(&px[o..o + 4], &HEADLESS_BADGE_EDGE, "size {size}");
        }
    }

    #[test]
    fn the_template_headless_badge_adds_an_opaque_corner_and_stays_a_template() {
        let (rgba, w, h) = decode_rgba8(MENUBAR_TEMPLATE_PNG).expect("decodes");
        let out = template_with_headless_badge(rgba, w, h);
        assert_eq!(out.len(), (w * h * 4) as usize);
        let n = (w as usize).max(h as usize);
        let side = ((n as f32) * 0.26).round().clamp(4.0, (w.min(h) / 2) as f32) as usize;
        let (x, y) = (w as usize - 1, h as usize - 1);
        assert_eq!(out[(y * w as usize + x) * 4 + 3], 0xFF, "the corner square is opaque");
        assert_eq!(out[((h as usize - side) * w as usize + (w as usize - side)) * 4 + 3], 0xFF);
        let src = menubar_template_headless_source();
        assert!(src.is_template());
    }

    #[test]
    fn embedded_glyph_is_rgba8_at_2x_and_is_a_glyph_not_a_slab() {
        let (rgba, w, h) = decode_rgba8(MENUBAR_TEMPLATE_PNG).expect("decodes");
        assert_eq!((w, h), (36, 36));
        assert_eq!(rgba.len(), (36 * 36 * 4) as usize);
        let alphas = rgba.chunks(4).map(|px| px[3]);
        let opaque = alphas.clone().filter(|&a| a == 0xFF).count();
        let clear = alphas.filter(|&a| a == 0).count();
        assert!(clear > 200, "too little transparency ({clear} clear px) — did the backdrop get in?");
        assert!(opaque > 200, "too little ink ({opaque} opaque px) — is the mask empty?");
    }

    #[test]
    fn linux_brand_png_decodes() {
        let icon = linux_brand_source();
        match icon {
            IconSource::Rgba { rgba, width, height, template } => {
                assert_eq!((width, height), (71, 71));
                assert_eq!(rgba.len(), (width * height * 4) as usize);
                assert!(!template);
            }
            IconSource::Resource { .. } => panic!("expected RGBA"),
        }
    }

    #[test]
    fn argb_conversion() {
        assert_eq!(rgba_to_argb(&[1, 2, 3, 4, 5, 6, 7, 8]), vec![4, 1, 2, 3, 8, 5, 6, 7]);
    }

    #[test]
    fn windows_icon_asset_build_rs_embeds_actually_exists() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../cef/resources/win/agentmux.ico");
        assert!(
            path.exists(),
            "the Windows tray icon resource comes from {}; it does not exist",
            path.display()
        );
    }
}
