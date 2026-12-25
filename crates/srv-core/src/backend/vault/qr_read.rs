// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The QR codes in a picture an agent named, read inside srv with no window
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.2): the picture's text, never kept.
//!
//! The picture is untrusted, so its size is checked from its header before anything is decoded: a side over [`MAX_SIDE`]
//! pixels, more than [`MAX_PIXELS`] pixels in all, or a file over [`MAX_BYTES`] is refused before the `image` crate
//! allocates for it, and the decoder is also given an allocation limit. The reader is `rqrr` (pure Rust, no `unsafe`, no
//! build script, no file or network access), fed greyscale pixels. A failure says only that the code could not be read.
//! Callers run this off the async workers, with a time cap.

use std::io::Cursor;

use image::{ImageReader, Limits};
use zeroize::Zeroizing;

/// The longest side of a picture, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// The most pixels in a picture (16 megapixels).
pub const MAX_PIXELS: u64 = 16_000_000;
/// The largest picture file read.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// The most the decoder may allocate for one picture.
const MAX_ALLOC: u64 = 192 * 1024 * 1024;
/// The most codes read from one picture.
const MAX_CODES: usize = 100;
/// A picture longer than this on a side that shows no code is tried again at this size.
const RETRY_SIDE: u32 = 1024;

/// What an agent is told when a picture can't be read, whatever went wrong inside it.
pub const COULDNT: &str = "couldn't read the code";

/// Whether `bytes` start like a picture format the Vault reads.
pub fn looks_like_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF8")
        || (bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP")
        || is_bmp(bytes)
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
}

/// A bitmap: `BM`, two reserved words that are zero, and a header size one of the known sizes (a bare key that happens to start
/// with `BM` is not one).
fn is_bmp(bytes: &[u8]) -> bool {
    bytes.len() >= 26 && bytes.starts_with(b"BM") && bytes[6..10] == [0, 0, 0, 0] && matches!(u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]), 12 | 40 | 52 | 56 | 64 | 108 | 124)
}

/// What a picture held.
pub struct Codes {
    /// The text of each code read, in the order they were found (a code read twice is listed once).
    pub texts: Vec<Zeroizing<String>>,
    /// How many codes were seen in it that could not be read.
    pub unread: usize,
}

/// The text of each QR code in the picture that can be read. A caller that goes on to delete the picture uses [`read_all`].
pub fn read(bytes: &[u8]) -> Result<Vec<Zeroizing<String>>, String> {
    read_all(bytes).map(|codes| codes.texts)
}

/// [`read`], with how many codes could not be read.
pub fn read_all(bytes: &[u8]) -> Result<Codes, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("that picture is over {} MB: use a smaller one", MAX_BYTES / (1024 * 1024)));
    }
    let (width, height) = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok()).ok_or(COULDNT)?;
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("that picture is too large: at most {MAX_SIDE} x {MAX_SIDE} pixels and {} megapixels", MAX_PIXELS / 1_000_000));
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| COULDNT)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let grey = reader.decode().map_err(|_| COULDNT)?.into_luma8();
    let mut found = codes_in(&grey);
    if found.texts.is_empty() && width.max(height) > RETRY_SIDE {
        // A large screenshot with a small code in it reads better smaller.
        let (w, h) = if width >= height { (RETRY_SIDE, (u64::from(height) * u64::from(RETRY_SIDE) / u64::from(width)).max(1) as u32) } else { ((u64::from(width) * u64::from(RETRY_SIDE) / u64::from(height)).max(1) as u32, RETRY_SIDE) };
        let again = codes_in(&image::imageops::resize(&grey, w, h, image::imageops::FilterType::Triangle));
        // A code seen at full size that the smaller picture doesn't show at all is still unread.
        let unread = again.unread.max(found.unread.saturating_sub(again.texts.len()));
        found = Codes { unread, ..again };
    }
    if found.texts.is_empty() {
        return Err("no QR code was found in that picture".to_string());
    }
    Ok(found)
}

fn codes_in(grey: &image::GrayImage) -> Codes {
    let (w, h) = (grey.width() as usize, grey.height() as usize);
    let raw = grey.as_raw();
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| raw[y * w + x]);
    let mut out: Vec<Zeroizing<String>> = Vec::new();
    let grids = prepared.detect_grids();
    let mut unread = grids.len().saturating_sub(MAX_CODES);
    for grid in grids.into_iter().take(MAX_CODES) {
        let Ok((_, text)) = grid.decode() else {
            unread += 1;
            continue;
        };
        if !out.iter().any(|o| **o == text) {
            out.push(Zeroizing::new(text));
        }
    }
    Codes { texts: out, unread }
}

#[cfg(test)]
#[path = "qr_read_tests.rs"]
mod tests;
