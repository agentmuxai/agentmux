// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! No shell AgentMux starts for an agent asks a person for a credential.
//!
//! Written after a test in an agent's shell on narko ran `git credential fill`: no helper
//! answered, git fell back to the askpass program its environment carried (`SSH_ASKPASS`, which
//! Git for Windows points at its own `git-askpass.exe`), and a "Username for
//! https://github.com/o/r.git" window appeared on the operator's desktop (wish#84). An agent never
//! types a credential — its GitHub access goes through `gh-agent`, and a person's sign-ins go
//! through the Vault — so a credential window raised by a command an agent ran is at best an
//! interruption and at worst a place to phish the person.
//!
//! The programs that ask are `git` (through `GIT_ASKPASS`, or `SSH_ASKPASS` when that is unset or
//! empty) and `ssh` (through `SSH_ASKPASS`); Git Credential Manager has a switch of its own.
//! `GIT_TERMINAL_PROMPT=0` alone is not enough: git asks an askpass program *before* it checks
//! that switch, and the askpass program is what raised the window. Every variable is therefore
//! pointed at [`ASKPASS`], a program that fails at once and shows nothing: git then ends with
//! "could not read Username ... terminal prompts disabled", and ssh with its own auth failure.
//!
//! The person's own terminal panes keep their prompts: this is applied to an agent's environment
//! only. AgentMux's own `ssh` runs (an agent's SSH tool) set `SSH_ASKPASS` and
//! `SSH_ASKPASS_REQUIRE=force` for that one command, so those prompts still reach the person
//! through AgentMux's approval window.

use std::collections::HashMap;

/// The askpass program: `false`, which exits non-zero at once and shows nothing. A bare command
/// name, not a path: `git` refuses an askpass value with arguments on Windows (it execs the whole
/// string as the program), and `false` is present on every platform an agent runs on (macOS and
/// Linux ship it; Git for Windows does, and an agent's PATH has its directory). Where it is not
/// found, git still fails to start an askpass and disables the terminal prompt, so nothing opens
/// either way.
pub const ASKPASS: &str = "false";

/// Each variable and the prompt it stops.
pub const VARS: &[(&str, &str)] = &[
    // The terminal, for every tool that honours git's switch.
    ("GIT_TERMINAL_PROMPT", "0"),
    // git's own askpass, and the one it falls back to when `GIT_ASKPASS` is unset or empty.
    ("GIT_ASKPASS", ASKPASS),
    ("SSH_ASKPASS", ASKPASS),
    // OpenSSH 8.4+: never use an askpass because the inherited one looks usable (no terminal, a
    // DISPLAY set). Older ssh ignores it and runs the program above, which fails the same way.
    ("SSH_ASKPASS_REQUIRE", "never"),
    // Git Credential Manager's own UI (GCM_INTERACTIVE's older answers `never` accepts).
    ("GCM_INTERACTIVE", "never"),
];

/// Set the variables in an environment map, overwriting whatever it carried.
pub fn apply(env: &mut HashMap<String, String>) {
    for (name, value) in VARS {
        env.insert((*name).to_string(), (*value).to_string());
    }
}

/// Set them in this process's own environment, which everything it starts inherits.
pub fn apply_to_process() {
    for (name, value) in VARS {
        std::env::set_var(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variable_is_set_and_an_inherited_askpass_is_replaced() {
        let mut env: HashMap<String, String> = [
            // What Git for Windows hands a shell: its own askpass, the one that raised the window.
            ("SSH_ASKPASS".to_string(), "C:/Program Files/Git/mingw64/bin/git-askpass.exe".to_string()),
            ("GIT_ASKPASS".to_string(), "/usr/lib/git-core/git-gui--askpass".to_string()),
            ("GIT_TERMINAL_PROMPT".to_string(), "1".to_string()),
        ]
        .into();
        apply(&mut env);
        for (name, value) in VARS {
            assert_eq!(env[*name], *value, "{name}");
        }
        assert_eq!(env["SSH_ASKPASS"], ASKPASS, "the host's GUI askpass is not reachable from an agent's shell");
        assert_eq!(env.len(), VARS.len(), "nothing else is added");
    }

    #[test]
    fn the_askpass_is_one_program_name_that_git_can_run_without_arguments() {
        assert!(!ASKPASS.contains(' '), "git on Windows execs the whole value as the program");
        assert!(!ASKPASS.is_empty(), "git reads an empty value as unset and falls back to SSH_ASKPASS");
    }
}
