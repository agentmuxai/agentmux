// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The variables a command in the terminal starts with: this process's own.
//!
//! On Windows portable-pty starts from this process's variables and then writes the ones saved in the registry, the
//! machine's and the user's, over them. A saved variable of the same name then won over the value the agent was started
//! with, and one that was left out for the agent on purpose came back. Without the wrapper a command gets the CLI's
//! variables and nothing else, so it gets the same with it.

use std::ffi::OsString;

use portable_pty::CommandBuilder;

/// Gives `cmd`, which holds whatever the terminal library starts from, the variables in `own` and no others. What the
/// wrapper changes on purpose is set after this.
pub(crate) fn use_own(cmd: &mut CommandBuilder, own: impl IntoIterator<Item = (OsString, OsString)>) {
    cmd.env_clear();
    for (name, value) in own {
        cmd.env(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(name, value)| (name.into(), value.into())).collect()
    }

    /// `library`: what the terminal library starts from, here in place of the real registry.
    fn merged(library: &[(&str, &str)], own: &[(&str, &str)]) -> CommandBuilder {
        let mut cmd = CommandBuilder::new("a-command");
        for (name, value) in library {
            cmd.env(name, value);
        }
        use_own(&mut cmd, vars(own));
        cmd
    }

    fn value<'a>(cmd: &'a CommandBuilder, name: &str) -> Option<&'a str> {
        cmd.get_env(name).and_then(|v| v.to_str())
    }

    #[test]
    fn a_saved_variable_does_not_win_over_the_processs_own() {
        let cmd = merged(
            &[("AGENTMUX_AGENT_ID", "an-old-name"), ("TEMP", "C:\\saved")],
            &[("AGENTMUX_AGENT_ID", "this-agent"), ("TEMP", "C:\\own")],
        );
        assert_eq!(value(&cmd, "AGENTMUX_AGENT_ID"), Some("this-agent"));
        assert_eq!(value(&cmd, "TEMP"), Some("C:\\own"));
    }

    #[test]
    fn a_saved_variable_the_process_does_not_have_stays_out() {
        let cmd = merged(&[("LEFT_OUT_ON_PURPOSE", "saved")], &[("HOME", "/home/a")]);
        assert_eq!(value(&cmd, "LEFT_OUT_ON_PURPOSE"), None);
        assert_eq!(value(&cmd, "HOME"), Some("/home/a"));
    }

    /// Windows has one variable whatever its case: `Path` in the registry is this process's `PATH`.
    #[cfg(windows)]
    #[test]
    fn the_path_is_the_processs_own_whatever_its_case() {
        let cmd = merged(&[("Path", "C:\\saved")], &[("PATH", "C:\\own")]);
        assert_eq!(value(&cmd, "Path"), Some("C:\\own"));
        assert_eq!(cmd.iter_full_env_as_str().filter(|(name, _)| name.eq_ignore_ascii_case("path")).count(), 1);
    }

    /// What the wrapper sets for the command comes after, and stays.
    #[test]
    fn what_the_wrapper_sets_afterwards_wins() {
        let mut cmd = merged(&[], &[("PAGER", "less")]);
        cmd.env("PAGER", "cat");
        assert_eq!(value(&cmd, "PAGER"), Some("cat"));
    }
}
