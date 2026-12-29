// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a running process is a program of a given signature, as macOS's own code signing check says
//! (`SecCodeCheckValidity` against a requirement), so the chain of certificates behind a signature is checked too.

use security_framework::os::macos::code_signing::{Flags, GuestAttributes, SecCode, SecRequirement};

/// Whether the process `pid` satisfies `requirement`. `false` when it can't be asked.
pub fn runs_signed_as(pid: u32, requirement: &str) -> bool {
    let Ok(requirement) = requirement.parse::<SecRequirement>() else { return false };
    let mut attributes = GuestAttributes::new();
    attributes.set_pid(pid as libc::pid_t);
    SecCode::copy_guest_with_attribues(None, &attributes, Flags::NONE).is_ok_and(|code| code.check_validity(Flags::NONE, &requirement).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_program_of_the_system_satisfies_apples_requirement_for_itself_and_for_no_other() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().expect("start sleep");
        let own = runs_signed_as(child.id(), "anchor apple and identifier \"com.apple.sleep\"");
        let other = runs_signed_as(child.id(), "anchor apple and identifier \"com.apple.Terminal\"");
        let _ = child.kill();
        let _ = child.wait();
        assert!(own, "sleep is Apple's");
        assert!(!other);
    }

    /// Run by the test below, as a program that stays up.
    #[test]
    #[ignore = "a helper of the test below"]
    fn held_open() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    /// A program anybody signs under the Terminal's name is not Apple's.
    #[test]
    fn a_program_signed_under_apples_name_by_no_one_is_not_apples() {
        let dir = tempfile::tempdir().expect("a folder");
        let copy = dir.path().join("Terminal");
        std::fs::copy(std::env::current_exe().expect("this program"), &copy).expect("copy it");
        let signed = Command::new("/usr/bin/codesign").args(["-f", "-s", "-", "-i", "com.apple.Terminal"]).arg(&copy).status().expect("run codesign");
        assert!(signed.success());
        let mut child = Command::new(&copy)
            .args(["--ignored", "--exact", "backend::macos_signature::tests::held_open"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the copy");
        let claimed = runs_signed_as(child.id(), "identifier \"com.apple.Terminal\"");
        let apples = runs_signed_as(child.id(), "anchor apple and identifier \"com.apple.Terminal\"");
        let _ = child.kill();
        let _ = child.wait();
        assert!(claimed, "it does carry the name");
        assert!(!apples);
    }
}
