// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const ONE: &[u8] = include_bytes!("qr_fixtures/qr_one.png");
const TWO: &[u8] = include_bytes!("qr_fixtures/qr_two.png");
/// [`TWO`] with most of the second code's data painted over: it is still found, and can't be read.
const ONE_UNREADABLE: &[u8] = include_bytes!("qr_fixtures/qr_one_unreadable.png");
const FIRST: &str = "otpauth://totp/Example:me@example.test?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Example&algorithm=SHA256&digits=8&period=45";
const SECOND: &str = "otpauth://totp/Other:you@example.test?secret=MFRGGZDFMZTWQ2LKNNWG23TPOA&issuer=Other";

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { 0xedb8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

/// A PNG with only a header chunk that claims `width` x `height` pixels: nothing follows it, so a reader that allocated for the
/// size it claims would be asked for gigabytes.
fn header_only(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend(width.to_be_bytes());
    ihdr.extend(height.to_be_bytes());
    ihdr.extend([8, 0, 0, 0, 0]);
    let mut body = b"IHDR".to_vec();
    body.extend(&ihdr);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(13u32.to_be_bytes());
    png.extend(&body);
    png.extend(crc32(&body).to_be_bytes());
    png
}

fn texts(found: Vec<Zeroizing<String>>) -> Vec<String> {
    found.into_iter().map(|t| t.to_string()).collect()
}

#[test]
fn a_picture_with_one_code_gives_its_text_and_a_picture_with_two_gives_both_in_order() {
    assert_eq!(texts(read(ONE).unwrap()), [FIRST]);
    assert_eq!(texts(read(TWO).unwrap()), [FIRST, SECOND]);
}

#[test]
fn a_picture_with_no_code_says_so() {
    let blank = {
        let mut out = Vec::new();
        image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(200, 200, image::Luma([255]))).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    assert_eq!(read(&blank).unwrap_err(), "no QR code was found in that picture");
}

#[test]
fn garbage_and_truncated_pictures_are_refused_cleanly() {
    for bad in [&b""[..], b"not a picture at all", &[0u8; 64], &[0xffu8; 4096], &b"\x89PNG\r\n\x1a\n"[..], &ONE[..ONE.len() / 2], &ONE[..40], &TWO[..100]] {
        let err = read(bad).expect_err("a bad picture is refused");
        assert!(err == COULDNT || err.starts_with("no QR code"), "{err}");
    }
    let mut flipped = ONE.to_vec();
    for i in (60..flipped.len()).step_by(7) {
        flipped[i] ^= 0x5a;
    }
    // A damaged picture may or may not still hold a readable code: it must not panic or hang.
    let _ = read(&flipped);
}

#[test]
fn a_header_that_claims_a_huge_picture_is_refused_before_anything_is_allocated() {
    for (w, h) in [(100_000, 100_000), (4097, 1), (1, 4097), (4096, 4096), (u32::MAX, u32::MAX), (0, 10)] {
        let err = read(&header_only(w, h)).expect_err("too large or empty");
        assert!(err.contains("too large") || err == COULDNT, "{w}x{h}: {err}");
    }
    assert!(read(&header_only(4000, 4000)).unwrap_err() == COULDNT, "16 megapixels is allowed by size, and then there is no picture data to read");
}

#[test]
fn a_file_over_the_size_cap_is_refused_and_picture_formats_are_told_from_their_first_bytes() {
    let big = vec![0u8; MAX_BYTES + 1];
    assert!(read(&big).unwrap_err().contains("MB"));
    assert!(looks_like_image(ONE));
    assert!(!looks_like_image(b"otpauth://totp/x?secret=ABC"));
    assert!(!looks_like_image(b"{\"version\":1}"));
}

#[test]
fn a_bare_key_that_starts_with_bm_is_text_and_a_bitmap_header_is_a_picture() {
    assert!(!looks_like_image(b"BMFRGGZDFMZTWQ2LKNNWG23TPOA\n"));
    let mut bmp = vec![0u8; 54];
    bmp[0] = b'B';
    bmp[1] = b'M';
    bmp[14] = 40;
    assert!(looks_like_image(&bmp));
}

#[test]
fn a_code_that_is_found_and_cannot_be_read_is_counted() {
    let found = read_all(ONE_UNREADABLE).unwrap();
    assert_eq!(found.unread, 1);
    assert_eq!(texts(found.texts), [FIRST]);
    assert_eq!(read_all(TWO).unwrap().unread, 0);
}
