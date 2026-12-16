// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A copy of a CLI on the person's PATH that is only a launcher.
//!
//! GitHub's Copilot launcher can sit on PATH before the real CLI is downloaded: its first run prints
//! "Install GitHub Copilot CLI? [y/N]" and fetches ~140 MB. Used as the agent's CLI, that prompt would
//! appear inside the sign-in terminal. A copy that answers `--version` with text and no version is not a
//! CLI yet, so it is passed over and AgentMux's own install (with its progress card) is used, before the
//! sign-in panel. A copy that can't be asked (it timed out, or printed nothing) is taken as the CLI.

use std::time::Duration;

/// Providers whose PATH copy can be a launcher that installs the real CLI on first use.
const LAUNCHER_PROVIDERS: &[&str] = &["copilot"];

const ASK_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether `printed`, what `--version` wrote (either stream), is a launcher's answer: some text, and no version in it.
/// Nothing printed is not one: a slow or failing CLI is not told apart from a launcher by silence.
pub(crate) fn is_launcher_answer(printed: &str) -> bool {
    let printed = printed.trim();
    !printed.is_empty() && crate::backend::cli_notice::version_token(printed.trim_end_matches('.')).is_none()
}

/// What `<cli> --version` wrote to stdout and stderr, whatever its exit code; `None` if it didn't answer in time.
async fn ask_version(path: &str) -> Option<String> {
    let mut cmd = crate::backend::pane_env::make_cli_cmd(path);
    crate::backend::pane_env::sanitize_external_command(&mut cmd);
    cmd.arg("--version").stdin(std::process::Stdio::null());
    let out = tokio::time::timeout(ASK_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    Some(format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// Whether the copy at `path` is the CLI itself. Only a provider whose launcher can stand in for it is asked;
/// every other copy is taken as it is.
pub(crate) async fn is_the_cli(provider_id: &str, path: &str) -> bool {
    if !LAUNCHER_PROVIDERS.contains(&provider_id) {
        return true;
    }
    match ask_version(path).await {
        Some(printed) => !is_launcher_answer(&printed),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_cli_is_not_a_launcher() {
        assert!(!is_launcher_answer("GitHub Copilot CLI 1.0.122.\n"));
        assert!(!is_launcher_answer("1.0.125\n\n"));
    }

    #[test]
    fn the_launchers_install_prompt_is_a_launcher() {
        let prompt = "Installation instructions: https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli\nInstall GitHub Copilot CLI? [y/N]";
        assert!(is_launcher_answer(prompt));
    }

    #[test]
    fn silence_is_not_a_launcher() {
        assert!(!is_launcher_answer(""));
        assert!(!is_launcher_answer("\n\n"));
    }

    #[tokio::test]
    async fn a_provider_without_a_launcher_is_never_asked() {
        assert!(is_the_cli("claude", "/no/such/claude").await);
    }

    #[tokio::test]
    async fn a_copy_that_cannot_be_run_is_taken_as_the_cli() {
        assert!(is_the_cli("copilot", "/no/such/copilot").await);
    }
}
