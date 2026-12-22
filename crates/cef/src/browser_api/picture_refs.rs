// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which pictures a snapshot or a `find` gives a reference to.
//!
//! A picture is not something an agent clicks, so it has no reference by default. The picture of a QR code that a site shows
//! when it sets up an authenticator is the one an agent has to name (`Browser capture` with `qr`), so:
//! - a snapshot or `find` gives a reference to a picture whose accessible name says it is a code to scan (`QR code`, `Scan
//!   this`, `barcode`, `authenticator`);
//! - a `find` that asks for the role `image` gives a reference to every picture it lists, named or not (a picture with no
//!   alt text is only found this way).
//!
//! Every other picture stays without one, so a page's many images cost the agent nothing.

/// Whether `role` is the accessibility role of a picture (an `img`, an inline `svg`).
pub(super) fn is_picture_role(role: &str) -> bool {
    ["image", "img", "graphics-document", "graphics-symbol", "svgroot"].iter().any(|r| role.eq_ignore_ascii_case(r))
}

/// Whether a picture's name says it is a code to scan.
pub(super) fn is_code_picture(role: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    is_picture_role(role) && ["qr", "barcode", "scan", "authenticator"].iter().any(|w| name.contains(w))
}

/// Whether a picture was asked for by its role (`find` with role `image`), whatever its name.
pub(super) fn asked_for(role: &str, wanted: Option<&str>) -> bool {
    is_picture_role(role) && wanted.is_some_and(is_picture_role)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_named_as_a_code_to_scan_gets_a_reference_and_other_pictures_do_not() {
        for name in ["QR code", "Scan this code with your app", "Authenticator setup", "2FA barcode"] {
            assert!(is_code_picture("image", name), "{name}");
        }
        assert!(is_code_picture("graphics-document", "qr"));
        for name in ["", "Company logo", "Profile photo"] {
            assert!(!is_code_picture("image", name), "{name:?}");
        }
        assert!(!is_code_picture("button", "QR code"), "a button already has one, and is not a picture");
        assert!(!is_code_picture("StaticText", "Scan the QR code"));
    }

    #[test]
    fn a_find_for_the_role_image_references_every_picture_it_lists_and_no_other_role() {
        assert!(asked_for("image", Some("image")));
        assert!(asked_for("img", Some("Image")));
        assert!(!asked_for("image", None), "a find with no role does not hand a reference to every picture");
        assert!(!asked_for("image", Some("button")));
        assert!(!asked_for("link", Some("image")));
    }
}
