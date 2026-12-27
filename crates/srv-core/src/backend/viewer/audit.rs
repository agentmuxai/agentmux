// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Audit's rows for what a paired device does on this computer
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.5, "Audit rows").
//!
//! Each is an action row (`log_fleet_action_audit`): the actor is the device, the target the agent it acted on,
//! the outcome `viewer.<act>`, and the reason says what kind of device it is, how this computer knows the device
//! did it, and, for a computer, that the person's name is the computer's own claim.
//!
//! - The actor is `<user>@<computer>` for a computer that names its person, else `<name> (computer)` or
//!   `<name> (phone)`. Each always holds an `@` or a space, so the Audit never takes it for an agent, the
//!   operator or the person (`audit_query`), and a `:` in a name is shown as `-`, so no name reads as `agent:<id>`.
//! - A message a device sent is recorded when its line is stored, with the line's position
//!   ([`note_landed`]), never its text: the text is in the conversation, as for any message.
//!
//! What the host's own person does to a device (a grant, a revoke, stopping its viewing, a setting) is recorded
//! as their call, like any other (`rpc::action_commands`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use crate::backend::mps::StreamPos;
use crate::backend::storage::viewer_devices::{DeviceKind, ViewerDevice};

/// The longest name part kept in a row.
const MAX_NAME: usize = 64;

/// How this computer knows the device did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    /// The pairing code shown on this screen (a device pairing; its name and kind are its own words).
    Code,
    /// Its viewer token (a phone's reads).
    Token,
    /// Its token, and the request signed by the key it paired with.
    Signed,
    /// The request signed by its install key, for a computer of mine that is ticked on this one.
    Install,
}

impl Proof {
    fn as_str(self) -> &'static str {
        match self {
            Proof::Code => "the pairing code shown on this computer",
            Proof::Token => "its viewer token",
            Proof::Signed => "signed by its paired key",
            Proof::Install => "signed by its install key; ticked for it on this computer",
        }
    }
}

/// A paired device, as its rows name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerActor {
    pub device_id: String,
    pub name: String,
    pub kind: DeviceKind,
    /// The person on a computer, as that computer says: a claim, never proven here.
    pub user: Option<String>,
}

/// `text` without control characters, trimmed, at most [`MAX_NAME`] characters.
fn tidy(text: &str) -> String {
    let kept: String = text.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(MAX_NAME).collect::<String>().trim_end().to_string()
}

/// A name part of a row's actor: [`tidy`], with a `:` shown as `-`.
fn clean(text: &str) -> String {
    let kept = tidy(text).replace(':', "-");
    if kept.is_empty() { "unnamed".to_string() } else { kept }
}

impl ViewerActor {
    /// `device`, with the person its request named (`user`), kept only for a computer, tidied (it is stored beside
    /// the message too, `amx.user`).
    pub fn of(device: &ViewerDevice, user: Option<&str>) -> Self {
        let user = user.filter(|_| device.kind == DeviceKind::Computer).map(tidy).filter(|u| !u.is_empty());
        Self { device_id: device.device_id.clone(), name: device.device_name.clone(), kind: device.kind, user }
    }

    /// The row's actor: `<user>@<computer>`, `<name> (computer)` or `<name> (phone)`.
    pub fn label(&self) -> String {
        match (&self.user, self.kind) {
            (Some(user), _) => format!("{}@{}", clean(user).replace('@', "-"), clean(&self.name)),
            (None, kind) => format!("{} ({})", clean(&self.name), kind.as_str()),
        }
    }

    fn reason(&self, proof: Proof, detail: Option<&str>) -> String {
        let mut reason = format!("paired {} {}; {}", self.kind.as_str(), self.device_id, proof.as_str());
        if self.user.is_some() {
            reason.push_str("; the person's name is claimed by the paired computer");
        }
        if let Some(detail) = detail.filter(|d| !d.is_empty()) {
            reason.push_str("; ");
            reason.push_str(detail);
        }
        reason
    }
}

/// One row: `actor` did `act` (`viewer.<act>`) to `agent` (empty for none), proven by `proof`. `refused` says
/// why it was not done.
pub fn record(actor: &ViewerActor, act: &str, agent: &str, proof: Proof, detail: Option<&str>, refused: Option<&str>) {
    let reason = actor.reason(proof, detail);
    crate::backend::reactive::get_global_handler().log_fleet_action_audit(
        Some(&actor.label()),
        agent,
        "",
        &format!("viewer.{act}"),
        refused.is_none(),
        refused,
        "",
        Some(&reason),
    );
}

/// A computer of mine that this one watches offered a new certificate, and it was taken from its signed offer.
pub fn certificate_changed(host: &str) {
    crate::backend::reactive::get_global_handler().log_fleet_action_audit(
        Some(&format!("{} (computer)", clean(host))),
        "",
        "",
        "viewer.certificate",
        true,
        None,
        "",
        Some("its viewer certificate changed; taken from an offer signed by its install key"),
    );
}

/// What a computer of mine may do here changed from `from` to `to`, each as (Watch, Drive): `by` changed it, and
/// `why` says what for.
pub fn list_changed(by: &str, computer: &str, from: (bool, bool), to: (bool, bool), why: &str) {
    let on = |ticked: bool| if ticked { "on" } else { "off" };
    let words = |(watch, drive): (bool, bool)| format!("Watch {}, Drive {}", on(watch), on(drive));
    let reason = format!("{}; {} -> {}; {why}", clean(computer), words(from), words(to));
    crate::backend::reactive::get_global_handler().log_fleet_action_audit(Some(by), "", "", "viewer.list", true, None, "", Some(&reason));
}

/// A device answered the code this computer shows with a wrong one. Nothing about it is proven: its name and kind
/// are its own words.
pub fn wrong_pairing_code(name: &str, kind: DeviceKind) {
    let label = format!("{} ({})", clean(name), kind.as_str());
    let reason = "an unpaired device answered the pairing code shown on this computer with a wrong one; its name and kind are its own words";
    crate::backend::reactive::get_global_handler().log_fleet_action_audit(
        Some(&label),
        "",
        "",
        "viewer.pair",
        false,
        Some("a wrong pairing code"),
        "",
        Some(reason),
    );
}

/// Records the feed's opening now and its closing when the lease drops.
pub fn feed_opened(actor: ViewerActor, agent: &str, proof: Proof, lease: super::FeedLease) -> super::FeedLease {
    record(&actor, "feed-open", agent, proof, None, None);
    let agent = agent.to_string();
    lease.on_close(move || record(&actor, "feed-close", &agent, proof, None, None))
}

/// A device's message whose record was stored with its sender (`origin::stamp`) and waits for its position.
struct Landing {
    block_id: String,
    /// The device's name, as stored in the line's `amx`.
    device: String,
    message_id: String,
    actor: ViewerActor,
    agent: String,
    at: Instant,
}

static LANDING: OnceLock<parking_lot::Mutex<Vec<Landing>>> = OnceLock::new();
/// Entries waiting, read without the lock so storing a line costs nothing while no device is sending.
static WAITING: AtomicUsize = AtomicUsize::new(0);

fn landing() -> &'static parking_lot::Mutex<Vec<Landing>> {
    LANDING.get_or_init(|| parking_lot::Mutex::new(Vec::new()))
}

/// The record of `message_id`, sent by `actor` (stored as `device`) to `agent` in `block_id`, is about to be stored:
/// its row is written once the line lands ([`note_landed`]).
pub(super) fn expect_landing(block_id: &str, device: &str, message_id: &str, actor: ViewerActor, agent: &str) {
    let mut list = landing().lock();
    let now = Instant::now();
    list.retain(|l| now.duration_since(l.at) < super::origin::KEEP);
    let landing = Landing {
        block_id: block_id.to_string(),
        device: device.to_string(),
        message_id: message_id.to_string(),
        actor,
        agent: agent.to_string(),
        at: now,
    };
    list.push(landing);
    WAITING.store(list.len(), Ordering::Release);
}

/// Where line `n` of a run that starts at `pos` sits: the agent's zone when it was written there, else the block's.
fn position(pos: &[StreamPos], n: u64) -> Option<String> {
    let p = pos.iter().find(|p| p.stream.starts_with("g:")).or_else(|| pos.first())?;
    Some(format!("line {}:{} of {}", p.gen, p.line + n, p.stream))
}

/// The sender srv stored with line `line` (`amx`: device and message id), if a device sent it.
fn sent_by(line: &[u8]) -> Option<(String, String)> {
    // Cheap first: only a line that names a viewer is parsed.
    find(line, b"\"via\":\"viewer\"")?;
    let record: serde_json::Value = serde_json::from_slice(line).ok()?;
    let amx = record.get("amx")?;
    (amx.get("via")?.as_str()? == "viewer").then_some(())?;
    Some((amx.get("device")?.as_str()?.to_string(), amx.get("message_id")?.as_str()?.to_string()))
}

/// `records` (complete NDJSON lines) of `block_id` were handed to the transcript: `stored` says whether any copy was
/// written, `pos` where the counted ones landed (empty when none is counted). A device's message among them gets
/// its row, naming the line's position, never its text; one stored nowhere is recorded as not stored. A line is
/// matched to its send by block, device and message id: an id is the device's own, so two devices may use the
/// same one.
pub fn note_landed(block_id: &str, records: &[u8], pos: &[StreamPos], stored: bool) {
    if WAITING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut landed = Vec::new();
    {
        let mut list = landing().lock();
        for (n, line) in records.split(|b| *b == b'\n').enumerate() {
            let Some((device, message_id)) = sent_by(line) else { continue };
            let Some(at) = list.iter().position(|l| l.block_id == block_id && l.device == device && l.message_id == message_id) else {
                continue;
            };
            let l = list.remove(at);
            landed.push((l.actor, l.agent, position(pos, n as u64)));
        }
        WAITING.store(list.len(), Ordering::Release);
    }
    for (actor, agent, at) in landed {
        match at {
            Some(at) => record(&actor, "send", &agent, Proof::Signed, Some(&at), None),
            None if stored => record(&actor, "send", &agent, Proof::Signed, Some("its line's position is not known"), None),
            None => record(&actor, "send", &agent, Proof::Signed, None, Some("delivered, but its line was not stored")),
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
