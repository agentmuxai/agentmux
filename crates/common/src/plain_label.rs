// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Text a server chose (a sign-in prompt's realm) as one plain, bounded line.
//!
//! A realm is whatever the site's server sent. Shown in a sentence, written onto a login or logged, it must not hide
//! itself or reorder what is around it: no control characters, no Unicode format characters (direction overrides and
//! isolates, zero-width characters, the soft hyphen, tag characters) and no line or paragraph separators.

/// Whether `c` is invisible or changes how the text around it is read: a control character (Cc), a format character (Cf),
/// a line or paragraph separator (Zl, Zp).
pub fn is_hidden(c: char) -> bool {
    let u = c as u32;
    c.is_control()
        || matches!(u, 0x00AD | 0x061C | 0x06DD | 0x070F | 0x08E2 | 0x180E | 0x2028 | 0x2029 | 0xFEFF | 0x110BD | 0xE0001)
        || (0x0600..=0x0605).contains(&u)
        || (0x200B..=0x200F).contains(&u)
        || (0x202A..=0x202E).contains(&u)
        || (0x2060..=0x206F).contains(&u)
        || (0xFFF9..=0xFFFB).contains(&u)
        || (0x1D173..=0x1D17A).contains(&u)
        || (0xE0020..=0xE007F).contains(&u)
}

/// Whether `text` has nothing hidden in it.
pub fn is_plain(text: &str) -> bool {
    !text.chars().any(is_hidden)
}

/// `text` with every hidden character taken out, cut to at most `max` characters.
pub fn plain(text: &str, max: usize) -> String {
    text.chars().filter(|c| !is_hidden(*c)).take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_taken_out_and_the_rest_kept() {
        let hostile = "Admin\u{202E}gnp.exe\u{200B}\u{2066}x\u{FEFF}\u{00AD}\u{2028}y\n\u{7}z\u{E0041}";
        assert_eq!(plain(hostile, 100), "Admingnp.exexyz");
        assert_eq!(plain("Staging realm — ünï", 100), "Staging realm — ünï");
        assert!(is_plain("Staging realm") && !is_plain("a\u{202E}b") && !is_plain("a\u{200D}b") && !is_plain("a\nb") && !is_plain("a\u{2029}b"));
    }

    #[test]
    fn the_line_is_cut_to_its_bound_in_characters() {
        assert_eq!(plain(&"é".repeat(500), 80).chars().count(), 80);
        assert_eq!(plain("", 80), "");
    }
}
