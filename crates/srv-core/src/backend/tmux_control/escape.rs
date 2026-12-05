//! The two escapings of the protocol: tmux's own for pane output (`\033`), which we undo, and
//! tmux's command-line quoting, which we apply to every argument we send.

/// Undoes the escaping of `%output` and `%extended-output` data.
///
/// tmux writes every byte below 0x20, and the backslash, as `\` and three octal digits (`\033`,
/// `\134`); every other byte, including bytes of 0x80 and above, goes through raw, so the result
/// is bytes, not necessarily UTF-8. A backslash that is not followed by three octal digits of a
/// value up to `\377` is kept as it is: tmux never writes one, and dropping text from a damaged
/// line would be worse than showing it.
pub fn unescape_output(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'\\' {
            if let Some(byte) = octal_escape(&data[i + 1..]) {
                out.push(byte);
                i += 4;
                continue;
            }
        }
        out.push(data[i]);
        i += 1;
    }
    out
}

/// The byte of `ddd` at the start of `rest`, three octal digits worth at most 255.
fn octal_escape(rest: &[u8]) -> Option<u8> {
    let digits = rest.get(..3)?;
    let mut value: u16 = 0;
    for &d in digits {
        if !(b'0'..=b'7').contains(&d) {
            return None;
        }
        value = value * 8 + u16::from(d - b'0');
    }
    u8::try_from(value).ok()
}

/// Escapes `data` the way tmux's own output does, the inverse of [`unescape_output`]. Tests use
/// it to build lines; a client has no reason to.
#[cfg(test)]
pub fn escape_output(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for &b in data {
        if b < 0x20 || b == b'\\' {
            out.extend_from_slice(format!("\\{b:03o}").as_bytes());
        } else {
            out.push(b);
        }
    }
    out
}

/// Quotes one argument for a tmux command line: in double quotes, with the backslash, the double
/// quote and `$` (which tmux expands from the environment) escaped, and every control byte
/// written as an octal escape so the argument can never contain a line break, which would end
/// the command.
///
/// `#` is left alone: commands that format their argument (`rename-window`, `display-message`)
/// expand `#{...}`; use [`escape_format`] first when the text must stay literal.
pub fn quote_arg(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Doubles every `#`, so a format-expanding command shows `s` as typed.
pub fn escape_format(s: &str) -> String {
    s.replace('#', "##")
}
