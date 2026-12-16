// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A copy of a CLI on the person's PATH that is only a launcher.
//!
//! GitHub's Copilot launcher can sit on PATH before the real CLI is downloaded: its first run prints
//! "Install GitHub Copilot CLI? [y/N]" and fetches ~140 MB. Used as the agent's CLI, that prompt would
//! appear inside the sign-in terminal. A copy that doesn't report a version is not a CLI yet, so it is
//! passed over and AgentMux's own install (with its progress card) is used, before the sign-in panel.

/// Providers whose PATH copy can be a launcher that installs the real CLI on first use.
const LAUNCHER_PROVIDERS: &[&str] = &["copilot"];

/// Whether `raw`, what `--version` printed, names a version (`"GitHub Copilot CLI 1.0.122."`).
pub(crate) fn reports_a_version(raw: &str) -> bool {
    crate::backend::cli_notice::version_token(raw.trim_end_matches('.')).is_some()
}

/// Whether the copy at `path` is the CLI itself. Only a provider whose launcher can stand in for it is asked
/// (once per file: `get_cli_version` caches); every other copy is taken as it is.
pub(crate) async fn is_the_cli(provider_id: &str, path: &str) -> bool {
    if !LAUNCHER_PROVIDERS.contains(&provider_id) {
        return true;
    }
    reports_a_version(&super::cli_handlers::get_cli_version(path).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_cli_reports_a_version() {
        assert!(reports_a_version("GitHub Copilot CLI 1.0.122."));
        assert!(reports_a_version("1.0.125"));
    }

    #[test]
    fn the_launchers_install_prompt_is_not_a_version() {
        let prompt = "Installation instructions: https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli\nInstall GitHub Copilot CLI? [y/N]";
        assert!(!reports_a_version(prompt));
        assert!(!reports_a_version("unknown"));
        assert!(!reports_a_version(""));
    }

    #[tokio::test]
    async fn a_provider_without_a_launcher_is_never_asked() {
        assert!(is_the_cli("claude", "/no/such/claude").await);
    }
}
