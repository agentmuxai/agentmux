// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the key folder's access list is one only the system and administrators can use. The install makes the
//! folder with this list; the service reads the list back as text (SDDL) and refuses to run on a folder that does not
//! pass, so a folder someone else made or widened is never trusted with a key file.

/// The accounts that may be named in the list: the system and the built-in administrators, by short name and by SID.
const ALLOWED: [&str; 4] = ["SY", "BA", "S-1-5-18", "S-1-5-32-544"];

/// Whether the DACL part of `sddl` is protected from inheritance, names the system, and allows only [`ALLOWED`] accounts.
/// Anything that is not understood does not pass.
pub fn dacl_is_locked_down(sddl: &str) -> bool {
    let Some(dacl) = sddl.find("D:").map(|i| &sddl[i + 2..]) else { return false };
    let dacl = dacl.split("S:").next().unwrap_or("");
    let Some(open) = dacl.find('(') else { return false };
    let (flags, aces) = dacl.split_at(open);
    if !flags.contains('P') {
        return false;
    }
    let mut system = false;
    let mut count = 0;
    for ace in aces.split('(').skip(1) {
        let Some(body) = ace.strip_suffix(')') else { return false };
        let fields: Vec<&str> = body.split(';').collect();
        if fields.len() != 6 || fields[0] != "A" || !ALLOWED.contains(&fields[5]) {
            return false;
        }
        system |= fields[5] == "SY" || fields[5] == "S-1-5-18";
        count += 1;
    }
    system && count > 0
}

#[cfg(test)]
mod tests {
    use super::dacl_is_locked_down as ok;

    #[test]
    fn the_system_and_administrators_only_passes() {
        assert!(ok("D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
        assert!(ok("D:P(A;OICI;FA;;;S-1-5-18)"));
        assert!(ok("O:SYG:SYD:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)"));
    }

    #[test]
    fn any_other_account_or_a_deny_or_an_inherited_list_does_not() {
        for bad in [
            "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BU)",
            "D:PAI(A;OICI;FA;;;SY)(A;OICI;FRFX;;;WD)",
            "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;S-1-5-21-1-2-3-1001)",
            "D:PAI(D;OICI;FA;;;BA)(A;OICI;FA;;;SY)",
            "D:AI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)",
            "D:PAI(A;OICI;FA;;;BA)",
            "D:PAI",
            "D:P(A;OICI;FA;;;SY",
            "D:P(A;OICI;FA;;SY)",
            "",
            "O:SY",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }
}
