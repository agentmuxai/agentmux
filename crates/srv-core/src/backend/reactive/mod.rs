// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reactive messaging system for agent-to-agent terminal communication.
//! Port of Go's pkg/reactive/.
//!
//! Provides message injection into terminal panes, agent registration,
//! rate limiting, message sanitization, audit logging, and cross-host
//! polling via AgentMux Cloud service.

pub mod activity_watcher;
pub mod action_audit;
pub mod audit_store;
pub mod controller_wait;
pub mod cross_tier_dup;
pub mod cli_native_audit;
pub mod turn_audit;
pub mod handler;
mod handler_lock;
pub mod held_notes;
pub mod held_request;
mod heard;
pub mod leader_confirm;
pub mod progress_watcher;
pub mod poller;
pub mod rate_limiter;
pub mod registry;
pub mod post_secrets;
pub mod queued_copy;
pub mod sanitize;
pub mod sender;
pub mod sensitive_audit;
pub mod system_turn;
pub mod sent_audit;
pub mod start_wait;
pub mod transcript_request;
pub mod types;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod reagent_sig_tests;
#[cfg(test)]
mod wan_check_tests;
#[cfg(test)]
mod newer_peer_tests;
#[cfg(test)]
mod turn_gate_carry_tests;
#[cfg(test)]
mod trust_property_tests;
#[cfg(test)]
mod drone_run_tests;
#[cfg(test)]
mod trust_stop_label_tests;
#[cfg(test)]
mod request_fields_tests;
#[cfg(kani)]
mod trust_proofs;


// ---- Constants ----

/// Maximum message length in bytes. One number with the `agentmux jekt` endpoint's body limit.
pub const MAX_MESSAGE_LENGTH: usize = agentmux_common::jekt_local::MAX_MESSAGE_BYTES;

/// Suffix appended when a message is truncated.
pub const TRUNCATION_SUFFIX: &str = "\n[Message truncated]";

/// Maximum entries in the audit log ring buffer.
const AUDIT_LOG_MAX: usize = 100;

/// Woken whenever an agent registers, so jekts held for an absent agent are
/// replayed promptly (`SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md` §2.3).
/// `notify_one` does no I/O, so it is safe under the handler lock.
pub fn held_jekt_wake() -> &'static tokio::sync::Notify {
    static WAKE: std::sync::LazyLock<tokio::sync::Notify> =
        std::sync::LazyLock::new(tokio::sync::Notify::new);
    &WAKE
}

/// Woken whenever an agent registers, so the input held for an agent that was stopped goes out as soon
/// as it starts (`server/held_input.rs`). Its own, as a `Notify` hands one wake to one waiter.
pub fn held_input_wake() -> &'static tokio::sync::Notify {
    static WAKE: std::sync::LazyLock<tokio::sync::Notify> = std::sync::LazyLock::new(tokio::sync::Notify::new);
    &WAKE
}

/// Whether a delivery error is the target's spawn gate refusing to start it
/// (`run_agent_turn`'s "identity spawn gate: …"): not signed in. Recoverable
/// once the receiver signs in (SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md
/// Phase 0 item 4, G4).
pub fn is_spawn_gate_refusal(error: &str) -> bool {
    error.starts_with("identity spawn gate")
}

/// How the refusal of a turn that would have to wait for another spawn to renew the account's sign-in begins.
pub const SIGN_IN_RENEWING: &str = "sign-in is being renewed";

/// Whether a delivery error is [`SIGN_IN_RENEWING`]'s: the message is held and goes once the sign-in is renewed.
pub fn is_sign_in_renewing(error: &str) -> bool {
    error.starts_with(SIGN_IN_RENEWING)
}

/// How a refusal to deliver to an agent that can't work now begins: its
/// account is out of quota or signed out (`SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` §5).
/// Only where the message can't be
/// held: a LAN or cross-channel hop, a cron fire, a Swarm broadcast.
pub const UNAVAILABLE_PREFIX: &str = "agent unavailable: ";

/// Whether a delivery error is [`UNAVAILABLE_PREFIX`]'s refusal: recoverable
/// at the reset, confirmed sign-in or an account move.
pub fn is_unavailable_refusal(error: &str) -> bool {
    error.starts_with(UNAVAILABLE_PREFIX)
}

/// Whether a delivery error is worth retrying shortly, as is: the target is
/// still absent, rate-limited, its queue is full, it is starting,
/// restarting or stopping ("… try again shortly"), or its pane is open and
/// its controller is not there yet (`controller_wait`). Shared by the
/// held-jekt replay and the cron scheduler's pending fires, which must agree.
pub fn is_transient_delivery_error(error: &str) -> bool {
    error.starts_with("agent not found")
        || controller_wait::is_no_controller(error)
        || error.contains("rate limit")
        || error.contains("queue is full")
        || error.contains("try again shortly")
}

/// An agent just registered in `block_id`: replay what was held for it, wake
/// the relay subscription to take its names, and after an upgrade tell a
/// resumed agent once, whatever runs it
/// (`SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §5.2). No I/O here:
/// safe under the handler lock (the note is sent from a task of its own).
pub fn registered(block_id: &str) {
    start_wait::end(block_id);
    held_jekt_wake().notify_one();
    held_input_wake().notify_one();
    crate::backend::jobs::pending_wake().notify_one();
    crate::backend::upgrade_notice::on_registered(block_id);
    crate::backend::background_work::on_registered(block_id);
    crate::backend::sensitive_restart::on_registered(block_id);
    crate::backend::vault::request_notes::on_registered(block_id);
    crate::muxbus::cloud_subscriber::live_names::registration_changed();
}

/// Rate limit: max tokens (requests per second).
const RATE_LIMIT_MAX: u32 = 10;

/// Default poll interval for AgentMux poller (seconds).
pub const DEFAULT_POLL_INTERVAL_SECS: u64 = 30;

// ---- Re-exports ----

#[allow(unused_imports)]
pub use handler::{get_global_handler, Handler, ReactiveHandler};
#[allow(unused_imports)]
pub use poller::Poller;
#[allow(unused_imports)]
pub use sanitize::{
    broadcast_turn_message, device_turn_message, format_injected_message, sanitize_message, validate_agent_id,
    validate_muxbus_url,
};
#[allow(unused_imports)]
pub use types::*;

// ---- Helpers ----

/// Get current time as Unix milliseconds.
fn now_unix_millis() -> u64 {
    agentmux_common::time::now_ms_u64()
}

/// A short hex hash of a message, so the audit log can tell messages apart
/// without storing their text. `DefaultHasher`, not SHA-256: privacy, not
/// security (it was named `sha256_hex` until the §5.3 #7 cleanup).
fn audit_hash(input: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    // Use a fast non-crypto hash for audit log (privacy, not security)
    let mut hasher = DefaultHasher::new();
    input.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
