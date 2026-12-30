// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The desktop's own prompt for the Vault's "confirm it is you" (Linux):
// polkit's `CheckAuthorization` over the system bus, for an action whose default is `auth_self` (the person's own
// password, asked every time). The desktop's authentication agent draws the dialog and checks the password, so
// AgentMux never sees it, and a fingerprint reader works wherever the desktop has one set up
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §4.2).

use std::collections::HashMap;
use std::path::Path;

/// What the Vault asks the desktop to confirm: Reveal and Copy.
pub const ACTION_CONFIRM: &str = "ai.agentmux.vault-confirm";

/// The unencrypted export has a prompt of its own, which says that everything goes out without encryption.
pub const ACTION_EXPORT: &str = "ai.agentmux.vault-export";

/// The policy file that registers both actions. Without it polkit refuses the call as an unknown action.
pub const POLICY_FILE: &str = "/usr/share/polkit-1/actions/ai.agentmux.vault-confirm.policy";

/// The policy file's text, for Settings' "copy command" where no package installed it.
pub const POLICY_TEXT: &str = include_str!("../../../../../assets/linux/ai.agentmux.vault-confirm.policy");

/// How long the dialog may stay open before AgentMux stops waiting for it.
pub const DIALOG_WAIT_SECS: u64 = 180;

/// polkit's `AllowUserInteraction` flag: the agent may open a dialog.
#[cfg(target_os = "linux")]
const ALLOW_USER_INTERACTION: u32 = 1;

/// A challenge that comes back faster than a person could read a dialog is polkit saying there is no agent to ask.
const NO_AGENT_WITHIN_MS: u128 = 750;

/// What the desktop said.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The person confirmed it is them.
    Confirmed,
    /// The dialog opened and the person dismissed it (or it timed out): ask nothing else for this press.
    Dismissed,
    /// The desktop has no authentication agent to ask: this way is unavailable, the next one is tried.
    NoAgent,
    /// The call could not be made or polkit refused it outright: this way is unavailable, the next one is tried.
    Failed(String),
}

/// Whether the policy file is installed, which is what makes the call possible at all.
pub fn policy_installed() -> bool {
    Path::new(POLICY_FILE).is_file()
}

/// The shell command that installs the policy where no package did, for Settings to copy.
pub fn install_command() -> String {
    format!("sudo tee {POLICY_FILE} > /dev/null <<'AGENTMUX_POLICY'\n{POLICY_TEXT}AGENTMUX_POLICY\n")
}

/// Reads polkit's answer: `(is_authorized, is_challenge, details)` and how long the call took.
pub fn read_answer(authorised: bool, challenge: bool, details: &HashMap<String, String>, elapsed_ms: u128) -> Outcome {
    if authorised {
        return Outcome::Confirmed;
    }
    if details.contains_key("polkit.dismissed") {
        return Outcome::Dismissed;
    }
    if !challenge {
        return Outcome::Failed("the desktop's policy does not allow it here (for example, no active session)".to_string());
    }
    if elapsed_ms < NO_AGENT_WITHIN_MS {
        Outcome::NoAgent
    } else {
        Outcome::Dismissed
    }
}

/// The subject polkit is asked about: this process, named by its unique name on the system bus. A process id is never
/// used (polkit documents that form as racy), so the name is the only thing in it.
pub fn subject_of(bus_name: &str) -> (&'static str, HashMap<&'static str, String>) {
    ("system-bus-name", HashMap::from([("name", bus_name.to_string())]))
}

/// Asks the desktop to confirm the person for `action`, and waits for the dialog.
#[cfg(target_os = "linux")]
pub async fn check(action: &str) -> Outcome {
    use zbus::zvariant::Value;

    let started = std::time::Instant::now();
    let call = async {
        let bus = zbus::Connection::system().await.map_err(|e| format!("the system bus is not reachable: {e}"))?;
        let name = bus.unique_name().ok_or_else(|| "the system bus gave this process no name".to_string())?.to_string();
        let (kind, fields) = subject_of(&name);
        let subject: (&str, HashMap<&str, Value<'_>>) = (kind, fields.into_iter().map(|(k, v)| (k, Value::from(v))).collect());
        let details: HashMap<&str, &str> = HashMap::new();
        let reply = bus
            .call_method(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                Some("org.freedesktop.PolicyKit1.Authority"),
                "CheckAuthorization",
                &(subject, action, details, ALLOW_USER_INTERACTION, ""),
            )
            .await
            .map_err(|e| format!("polkit did not answer: {e}"))?;
        let answer: (bool, bool, HashMap<String, String>) = reply.body().deserialize().map_err(|e| format!("polkit's answer was not understood: {e}"))?;
        Ok::<_, String>(answer)
    };
    match tokio::time::timeout(std::time::Duration::from_secs(DIALOG_WAIT_SECS), call).await {
        Err(_) => Outcome::Dismissed,
        Ok(Err(why)) => Outcome::Failed(why),
        Ok(Ok((authorised, challenge, details))) => read_answer(authorised, challenge, &details, started.elapsed().as_millis()),
    }
}

/// Off Linux there is no polkit: the system's own prompt is used instead.
#[cfg(not(target_os = "linux"))]
pub async fn check(_action: &str) -> Outcome {
    Outcome::Failed("polkit is a Linux desktop service".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> HashMap<String, String> {
        HashMap::new()
    }

    #[test]
    fn the_subject_is_a_bus_name_and_never_a_process_id() {
        let (kind, fields) = subject_of(":1.42");
        assert_eq!(kind, "system-bus-name");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields["name"], ":1.42");
        assert!(!fields.contains_key("pid") && !fields.contains_key("start-time"));
    }

    #[test]
    fn an_authorised_answer_confirms_the_person() {
        assert_eq!(read_answer(true, false, &none(), 5_000), Outcome::Confirmed);
    }

    #[test]
    fn a_dismissed_dialog_is_the_person_cancelling_not_a_missing_agent() {
        let dismissed = HashMap::from([("polkit.dismissed".to_string(), "true".to_string())]);
        assert_eq!(read_answer(false, true, &dismissed, 5), Outcome::Dismissed);
    }

    #[test]
    fn a_challenge_with_no_time_for_a_dialog_is_no_agent() {
        assert_eq!(read_answer(false, true, &none(), 20), Outcome::NoAgent);
        assert_eq!(read_answer(false, true, &none(), 4_000), Outcome::Dismissed);
    }

    #[test]
    fn a_refusal_with_no_challenge_is_a_failure_that_falls_to_the_next_way() {
        assert!(matches!(read_answer(false, false, &none(), 5), Outcome::Failed(_)));
    }

    #[test]
    fn the_policy_is_auth_self_asked_every_time_and_never_cached() {
        assert!(POLICY_TEXT.contains(r#"<action id="ai.agentmux.vault-confirm">"#));
        assert!(POLICY_TEXT.contains(r#"<action id="ai.agentmux.vault-export">"#));
        assert_eq!(POLICY_TEXT.matches("<allow_active>auth_self</allow_active>").count(), 2);
        assert_eq!(POLICY_TEXT.matches("<allow_any>no</allow_any>").count(), 2);
        assert_eq!(POLICY_TEXT.matches("<allow_inactive>no</allow_inactive>").count(), 2);
        // The values only: the file's own comment names the cached form it avoids.
        assert!(!POLICY_TEXT.contains("_keep</allow") && !POLICY_TEXT.contains("auth_admin</allow"));
    }

    #[test]
    fn the_copy_command_writes_the_whole_policy_to_the_policy_folder() {
        let command = install_command();
        assert!(command.starts_with("sudo tee /usr/share/polkit-1/actions/ai.agentmux.vault-confirm.policy"));
        assert!(command.contains(POLICY_TEXT));
        assert!(command.ends_with("AGENTMUX_POLICY\n"));
    }
}
