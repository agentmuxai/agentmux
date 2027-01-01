// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Sensitivity tier for a jekt message.
///
/// - `Info`: routine status / progress update; agent may act autonomously.
/// - `Coord`: task handoff or coordination; agent may act, human sees the marker.
/// - `Sensitive`: credential, destructive op, external side-effect; agent MUST
///   pause and ask the human operator before acting. A confirming reply from
///   another agent over muxbus is NOT sufficient.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JektTier {
    Info,
    #[default]
    Coord,
    Sensitive,
}

impl JektTier {
    /// The tier a wire value names: `None` for an empty one (nothing declared). A name this build does not know (a tier a
    /// newer AgentMux added) is read as [`JektTier::Sensitive`], the most careful: the declared tier can only raise how a
    /// message is handled (the handler also scans the text and weighs the proof), so a tier that cannot be read must not
    /// lower it to the default, and the message must not be refused as malformed either.
    pub fn from_wire(raw: &str) -> Option<JektTier> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" => None,
            "info" => Some(JektTier::Info),
            "coord" => Some(JektTier::Coord),
            "sensitive" => Some(JektTier::Sensitive),
            other => {
                tracing::warn!(tier = %other.chars().take(32).collect::<String>(), "jekt declares a tier this AgentMux does not know (made by a newer one): handled as sensitive");
                // TRUST-25: A declared tier this version does not know counts as declared `sensitive`.
                Some(JektTier::Sensitive)
            }
        }
    }
}

/// `InjectionRequest::jekt_tier`'s reader: a tier name this build does not know is [`JektTier::Sensitive`], not an error that
/// refuses the whole request. A value that is not text is read as nothing declared.
fn lenient_tier<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<JektTier>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw.and_then(|v| v.as_str().and_then(JektTier::from_wire)))
}

impl std::fmt::Display for JektTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JektTier::Info => write!(f, "info"),
            JektTier::Coord => write!(f, "coord"),
            JektTier::Sensitive => write!(f, "sensitive"),
        }
    }
}

/// Which install a request on a LAN route came from, as the install envelope showed it
/// (`backend::lan::envelope`, SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE section 5.1). Set by srv's LAN gate; never from a body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LanOrigin {
    /// No envelope, and nothing that excuses it.
    #[default]
    NoEnvelope,
    /// No envelope, from an address whose announcement carries no install id: a host from before envelopes, within the grace
    /// (`lan_gate::classify::old_host`). Never set for a sender that announces an install id.
    OldHost,
    /// The envelope held: this install sent it.
    Install(String),
    /// An envelope was sent and did not hold; the sentence says why.
    Refused(&'static str),
}

/// The person behind a jekt from a paired install (SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE section 7), set by srv's LAN gate
/// from the pairing it holds, never from a request: the field is `serde(skip)`, so no body sets it and no forward carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanPerson {
    /// `acct:<16 hex>` or `loc:<random>`.
    pub id: String,
    /// The name this machine paired under: a claim of that machine, shown as one.
    pub name: String,
    /// The handle the person's agents are addressed by (`name@handle`), unique on this machine.
    pub handle: String,
    pub relation: crate::backend::message_origin::OriginRelation,
    /// Paired by code or by hand.
    pub paired: bool,
}

impl LanPerson {
    /// Another person's: the marker says `person-verified`, and the tier is capped.
    pub fn is_other(&self) -> bool {
        self.relation == crate::backend::message_origin::OriginRelation::Other
    }

    /// The first characters of the id after its prefix, for the marker's `PERSON=<handle>:<short id>`.
    pub fn short_id(&self) -> String {
        self.id.split_once(':').map_or(self.id.as_str(), |(_, rest)| rest).chars().take(8).collect()
    }
}

/// The sender name of a scheduled fire. The name alone proves nothing: only [`SchedulerFire`] does.
pub const SCHEDULER_SENDER: &str = "cron";

/// What proves a fire of this AgentMux's own scheduler, set by the scheduler where it delivers in process.
/// `runs_for` is who the job runs for (an agent's name, or `operator`), filled in by srv from the identity that
/// stands behind the job's definition, never from a request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchedulerFire {
    /// The job's id.
    pub job_id: String,
    /// The job's name.
    pub job: String,
    /// The identity behind the job's current definition: an agent's UID, or empty for the operator.
    pub proof_uid: String,
    /// Who the job runs for, as the marker shows it.
    pub runs_for: String,
}

/// The sender name of a message from a drone's Message block. The name alone proves nothing: only [`DroneRun`] does.
pub const DRONE_SENDER: &str = "drone";

/// What proves a jekt is a message of a drone's run in this AgentMux: set by srv's drone executor where it delivers in
/// process, never read from a request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DroneRun {
    /// The drone's id.
    pub drone_id: String,
    /// The run's id; empty when the executor has none.
    pub run_id: String,
    /// The job ledger run that started this drone run, when a job did; empty for a run a person or agent fired.
    pub job_run_id: String,
    /// The agent that made the drone, as `agent:<id>`; empty when a person did.
    pub owner: String,
    /// Who saved the drone's newest version, when that is not its owner (`agent:<id>`, or `operator` for a person); empty otherwise.
    pub editor: String,
}

/// The sender of a message from a Chat conversation: the person's own key. It is no agent id (an id has no `:`, and a name
/// with one is made into a route name without it), so no agent can be registered or named under it.
pub const CHAT_SENDER: &str = "person:local";

/// What proves a jekt is a Chat message delivered by this AgentMux's own chat bridge: the conversation it came from.
/// Set by srv where it delivers in process, never read from a request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatVia {
    /// The conversation's id.
    pub conversation: String,
}

/// Request to inject a message into an agent's terminal.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InjectionRequest {
    /// Set only by this AgentMux's chat bridge, for a message it delivers from a conversation (see [`ChatVia`]). `skip`
    /// keeps it out of both directions: no request body can set it, and it never travels (a forwarded copy is unproven at
    /// the receiving end). A message that carries it is at most `TIER=info` and never has `ESCALATE`
    /// (`deliver_steps::decide_tier`): a message in Chat is never an approval of anything.
    #[serde(skip)]
    pub chat: Option<ChatVia>,
    /// Set only by the scheduler's in-process fire (see [`SchedulerFire`]), and only for a job whose definition has an
    /// identified writer. `skip` keeps it out of both directions: no request body can set it, and it never travels
    /// (a forwarded copy is unproven at the receiving end).
    #[serde(skip)]
    pub scheduler_fire: Option<SchedulerFire>,
    /// Set only by this AgentMux's drone executor, for a message a drone's Message block delivers in process (see
    /// [`DroneRun`]). `skip` keeps it out of both directions: no request body can set it, and it never travels. Boxed: the drone
    /// scheduler's tests overflow their stack if the request grows. A message that carries it is at most `TIER=coord` and never has `ESCALATE` (`deliver_steps::decide_tier`).
    #[serde(skip)]
    pub drone_run: Option<Box<DroneRun>>,
    pub target_agent: String,
    /// The name the sender addressed, when the delivery itself is addressed
    /// by UID (a replayed held jekt, or a target registered under another of
    /// its names): the marker's `TO=` says the name, as a live delivery's
    /// does, never the UID (#31433). Server-set only: `skip` keeps it out of
    /// both directions, so no request body can name the marker's target and
    /// it never travels (the receiving end renders its own).
    #[serde(skip)]
    pub marker_target: Option<String>,
    /// A held message that is given once more (`HeldJekt::is_again`): the body says so above the words, which keep the
    /// whole of their length limit. Server-set only, as `marker_target`.
    #[serde(skip)]
    pub given_again: bool,
    pub message: String,
    /// What a checked Jekt v2 envelope proved (kind, reply, priority, expiry): the marker says `V=2` and shows it. Set only by
    /// srv, once it has opened an envelope carried in `message`. `skip` keeps it out of both directions, so no request body
    /// can claim it and it never travels or is held.
    #[serde(skip)]
    pub v2: Option<crate::backend::jekt_v2::Delivery>,
    /// The public key a LAN signature was checked against, kept so the envelope in the message can be checked with it. srv sets
    /// it; `skip` as for `v2`.
    #[serde(skip)]
    pub lan_signer_key: Option<Vec<u8>>,
    /// The envelope this request arrived as, kept when it was opened into its words: the LAN signature was made over it, so it is
    /// what another AgentMux on this computer is passed. srv sets it; `skip` as for `v2`.
    #[serde(skip)]
    pub arrived_as: Option<Box<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// `none`: the sender asked for no reply (`REPLY=none` in the marker; `backend::ack_policy`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// The MSGID this message answers; a reply to a `reply: none` message is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    /// What the sender asked of the message beyond its words (kind, reply-by, lifetime, task, thread), settled by the sender's
    /// srv (`jekt_v2::settle`). Boxed: it is mostly absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<Box<agentmux_common::message_terms::MessageTerms>>,
    /// Sensitivity tier declared by the sender. When absent, defaults to `Coord`.
    /// The handler may escalate to `Sensitive` based on keyword scanning.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient_tier")]
    pub jekt_tier: Option<JektTier>,
    /// Delivery tier of this jekt (host/channel/lan/wan) — used in the marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_tier: Option<String>,
    /// Number of cross-instance HTTP forwards this request has already gone
    /// through (Tier 2a/2b/3 each increment before forwarding). Bounds a
    /// pathological cycle where two channels each hold a stale-but-
    /// PID-alive shared-registry entry pointing at the other for the same
    /// agent name — without this, such a cycle would forward back and
    /// forth indefinitely, hanging the original request (reagent P1 on
    /// PR #2350). `#[serde(default)]` so older callers (muxbus client,
    /// any request that predates this field) default to 0, unaffected.
    #[serde(default)]
    pub forward_hops: u8,
    /// A message sent again by the outbox (Jekt 2.1): the sender's pane has its echo already.
    #[serde(skip)]
    pub resent: bool,
    /// Unix seconds this jekt was signed at (part of the signed material,
    /// not just a display timestamp) — see `agentmux_common::jekt_sign` and
    /// `jekt_sig` below. `None` for unsigned/legacy requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts_secs: Option<i64>,
    /// Base64 HMAC-SHA256 signature over (request_id, source_agent,
    /// target_agent, ts_secs, message), produced by the sender's own
    /// `AGENTMUX_JEKT_KEY`. Verified against the claimed `source_agent`'s
    /// stored key (SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13.md §2.2).
    /// When that sender has a key on file, a missing or mismatched signature
    /// means "unverified": the message still delivers, as TRUST=unverified
    /// and TIER=sensitive, never silently trusted. See `sig_verified` for
    /// the other outcomes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jekt_sig: Option<String>,
    /// Server-computed verification outcome — `#[serde(skip_deserializing)]`
    /// means an attacker-supplied JSON body can NEVER set this field, even
    /// by including it; only `handle_reactive_inject`
    /// (`server/reactive.rs`, which has `AppState::mstore`) may set it,
    /// after independently looking up the claimed `source_agent`'s stored
    /// key and verifying `jekt_sig` against it, before handing the request
    /// to `Handler::inject_message` (which has no `Store` access by design:
    /// this module doesn't depend on `backend::storage`).
    /// `Some(true)` also comes from the caller's own identity token
    /// (`X-Agent-Token`) naming the claimed sender, without an HMAC.
    /// `None` = not checked (the claimed
    /// `source_agent` has never had a key minted, so there's nothing to
    /// verify against — see the rollout-safety note in
    /// `handle_reactive_inject`, this deliberately does NOT escalate a
    /// caller — e.g. the Slack/Discord/Telegram/WhatsApp bridges, or an
    /// agent not yet respawned since this feature shipped — that was never
    /// capable of signing in the first place). `Some(false)` is the real
    /// signal: this `source_agent` DOES have a key, and either no signature
    /// was given or it didn't match.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    // TRUST-3: A request cannot set the result of its own sender check.
    pub sig_verified: Option<bool>,
    /// Identity M4c-2d (SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md
    /// §6.5.9): the sender's UID, from the request's `Caller` — its
    /// `X-Agent-Token` — set by the srv handler that received it, and copied
    /// onto the audit entries this delivery writes. `#[serde(skip)]` both
    /// ways: a body can never set it, and it never rides a forwarding hop —
    /// distinct from the `source_uid` wire field §6.5.3 reserves for the MCP
    /// to set and sign (M4d). Empty = Unattributed.
    #[serde(skip)]
    pub audit_source_uid: String,
    /// Server-set only: a message from the local `agentmux jekt` endpoint with no token
    /// (the tmux support spec §7.2). It is labelled unproven: `TIER=info` and
    /// `TRUST=self-declared`, and nothing in its text can raise the tier (§7.2: "never sensitive").
    /// `#[serde(skip)]` both ways, so it never rides a hop and a body can never set it.
    #[serde(skip)]
    pub unproven: bool,
    /// Identity M4d-6: the UID a LAN v2 signature proved under the answering
    /// peer's pinned key (`server/reactive/lan_v2.rs`). Claimed by that LAN
    /// path only, never verified attribution; `#[serde(skip)]` like
    /// `audit_source_uid`. Empty = none.
    #[serde(skip)]
    pub lan_claimed_uid: String,
    /// When a held message was originally accepted (ms), set only by the
    /// held-jekt replay (`SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md` §2.4):
    /// the delivered header shows this as `TS` plus `HELD_FOR`, so a late
    /// message never reads as a current one. `#[serde(skip)]` both ways.
    #[serde(skip)]
    pub held_sent_at_ms: Option<i64>,
    /// Base64 Ed25519 signature over the same signed material as `jekt_sig`
    /// (request_id, source_agent, target_agent, ts_secs, message), produced
    /// by an AgentMux-operated WAN-tier service sender (currently only the
    /// GitHub review-notification consumer, "reagent") using a private key
    /// held only by the cloud service. Distinct from
    /// `jekt_sig` (host-tier HMAC, symmetric, one key per local instance) —
    /// see `agentmux_common::jekt_sign`'s module doc for why WAN needs an
    /// asymmetric scheme instead. `None` for any non-reagent WAN sender or
    /// any host/lan-tier request — this field is meaningless off the WAN
    /// tier and verification is skipped entirely when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reagent_sig: Option<String>,
    /// Which pinned public key `reagent_sig` claims to be signed under —
    /// see `agentmux_common::jekt_sign::reagent_public_key` for the
    /// rotation rationale. A legitimate sender always sends all four
    /// signing fields (`reagent_sig`, `reagent_key_id`, `reagent_msg_id`,
    /// `reagent_ts_secs`) together, so `None` here alongside a present
    /// `reagent_sig` is treated the same as no signature having been
    /// attempted at all (`reagent_verified` resolves to `None`, not
    /// `Some(false)`) — see `cloud_subscriber::sync_agent_reactive`'s match
    /// on all four fields. This does not weaken verification: dropping this
    /// field can only ever *lose* a legitimate `SIG=verified`/possible tier
    /// relaxation, never grant one — see `reagent_verified`'s doc comment
    /// below for what this field, once present, is now also used for
    /// besides rendering `SIG=`.
    ///
    /// Whichever caller builds the `InjectionRequest` that ultimately
    /// reaches `Handler::inject_message` MUST carry this field through from
    /// wherever it originated (e.g. `cloud_subscriber::sync_agent_reactive`
    /// copying it from the `Injection` it received) — `handler.rs`'s tier-
    /// relaxation gate checks THIS field, not just whether `reagent_sig`
    /// verified, so dropping it silently disables relaxation on that
    /// delivery path even when `reagent_verified` is correctly `Some(true)`
    /// (reagentx P0 on PR #2576 — exactly this omission on the WS path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reagent_key_id: Option<String>,
    /// Message id that was part of `reagent_sig`'s signed material — the
    /// same `id` the cloud relay gives each pending injection it hands
    /// this client. Distinct from `request_id` above, which is
    /// this request's own (possibly re-derived, e.g. across a cross-instance
    /// forward) identifier — `reagent_msg_id` must stay exactly what was
    /// signed for verification to succeed regardless of how `request_id`
    /// is set on this particular hop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reagent_msg_id: Option<String>,
    /// Unix seconds `reagent_sig` was signed at — part of the signed
    /// material, checked for anti-replay against a max-age window (the WS
    /// path's `cloud_subscriber::REAGENT_SIG_MAX_AGE_SECS`, or the HTTP
    /// path's own constant of the same name in `server/reactive.rs`), same
    /// purpose as `ts_secs`/`JEKT_SIG_MAX_AGE_SECS` for host-tier `jekt_sig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reagent_ts_secs: Option<i64>,
    /// Server-computed verification outcome for `reagent_sig` — same
    /// `#[serde(skip_deserializing)]` guarantee as `sig_verified`: no
    /// attacker-supplied JSON body can set this directly. Set by whichever
    /// caller actually received this WAN injection and independently
    /// verified `reagent_sig` against the pinned key —
    /// `cloud_subscriber::sync_agent_reactive` for the desktop app's WS
    /// delivery path, or `server/reactive.rs::verify_reagent_signature` for
    /// the HTTP `/agentmux/reactive/inject` path used by standalone pollers
    /// like `@agentmuxai/muxbus-client` (reagentx P1 on PR #41 — that path
    /// used to receive the four reagent_* fields over HTTP with nothing on
    /// the receiving end able to verify them at all). `Some(true)` renders
    /// `SIG=verified` in the marker; `Some(false)` (a `reagent_sig` was present but didn't
    /// verify) renders `SIG=invalid` — a real red flag, same spirit as
    /// host-tier's `TRUST=unverified`. `None` (no `reagent_sig` attempted)
    /// renders no `SIG=` field at all, keeping ordinary WAN traffic
    /// unchanged.
    ///
    /// **Never affects `TRUST`** — a reagent message reads
    /// `TRUST=network-claimed` whatever this field says; it shows only in
    /// `SIG=`.
    ///
    /// **DOES affect `TIER`.** As of
    /// `docs/specs/SPEC_JEKT_SENSITIVE_TIER_NARROWING_2026_08_15.md`
    /// (superseding `SPEC_JEKT_REAGENT_TRUST_RELAXATION_2026_08_14.md`'s
    /// narrower version of this same claim), `handler.rs`'s tier-escalation
    /// block only forces `TIER=sensitive` by delivery tier when this is
    /// `Some(false)` — a `reagent_sig` was present but did NOT
    /// cryptographically verify, i.e. an active forgery attempt, or verified
    /// only under a key other than the trusted production key (see
    /// `agentmux_common::jekt_sign::verify_trusted_reagent_jekt`). `None` (no
    /// signature attempted) falls through to the declared tier (default
    /// `coord`), same as any other self-declared sender. Declared-sensitive and
    /// keyword-match escalation still apply unconditionally on top of all
    /// of the above.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub reagent_verified: Option<bool>,
    /// With `reagent_verified == Some(false)`: the signature is genuine under the trusted key and failed only the
    /// age rules, so the marker says `SIG=expired`, not `SIG=invalid`. It changes only that word: the tier and the
    /// stop are those of `Some(false)`. Set by the cloud subscriber only, never read from a body.
    #[serde(skip)]
    pub reagent_expired: bool,
    /// Base64 Ed25519 signature over the same signed material as `jekt_sig`/
    /// `reagent_sig`, produced by the claimed `source_agent`'s own LAN
    /// signing key (`AGENTMUX_LAN_KEY`, read client-side in `agentmux-mcp` —
    /// see `agentmux_common::jekt_sign::sign_lan_jekt`). Meaningless off the
    /// LAN tier, same scoping as `reagent_sig` being WAN-only. See
    /// docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §2.3/§2.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_sig: Option<String>,
    /// Server-computed verification outcome for `lan_sig` —
    /// `#[serde(skip_deserializing)]` guarantee identical to `sig_verified`/
    /// `reagent_verified`: no attacker-supplied JSON body can set this
    /// directly. Set by `handle_reactive_inject` after looking up the
    /// claimed `source_agent`'s LAN public key (a LAN round-trip via
    /// `LanDiscovery::find_agent_lan_pubkey` — unlike host-tier's
    /// synchronous local lookup, this one is async) and independently
    /// verifying `lan_sig` against it.
    ///
    /// `None` — no `lan_sig` attempted, OR the claimed sender has no LAN
    /// public key this instance could find (never minted one, or genuinely
    /// unreachable on the LAN right now) — nothing to check against, same
    /// "don't escalate a caller that was never capable of signing"
    /// semantics `sig_verified`'s `None` case documents. `Some(true)` renders
    /// `TRUST=lan-verified` in the marker; `Some(false)` (a `lan_sig` was
    /// present, a public key WAS found, but it didn't verify — someone tried
    /// to forge a specific agent's identity) is a real red flag, same
    /// spirit as host-tier's `TRUST=unverified` and WAN's `SIG=invalid` —
    /// forces `TIER=sensitive` unconditionally
    /// (`docs/specs/SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md` §2.4/§2.5).
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub lan_verified: Option<bool>,
    /// The person behind this jekt, when it came from a paired install (see [`LanPerson`]). `serde(skip)`: srv sets it from its own
    /// records, a body cannot, and it never travels or is held.
    #[serde(skip)]
    pub lan_person: Option<LanPerson>,
    /// Which install sent this request over a LAN route (see [`LanOrigin`]). `serde(skip)`: set by srv, never by a body.
    #[serde(skip)]
    pub lan_origin: LanOrigin,
    /// Who the sender was proven to be, kept with the delivery (`backend::jekt_sender`). Set by srv from its own checks;
    /// `skip`: no body sets it, and it never travels. Boxed: the request is carried everywhere.
    #[serde(skip)]
    pub sender_proof: Option<Box<crate::backend::jekt_sender::SenderProof>>,
    /// Set only by srv, for a receipt it made for a message that came over the LAN from this install (its envelope held): the receipt
    /// goes to that install, whatever agents here are called. `serde(skip)`: no body sets it, and it never travels. Boxed: the request is
    /// carried everywhere.
    #[serde(skip)]
    pub route_install: Option<Box<str>>,
    /// The key of the install that sent this request, when its envelope held and the signed-in account lists that install live (my own
    /// machine that this one is not paired with): what ties the install to my person where there is no stored pairing. `serde(skip)`:
    /// set by srv from the envelope, never by a body. Boxed: the request is carried everywhere.
    #[serde(skip)]
    pub lan_account_key: Option<Box<[u8; 32]>>,
    /// The sending instance's channel id, as declared by the sender and bound
    /// into `channel_sig`'s signed material
    /// (`SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md` §D5). Client-supplied,
    /// like `source_agent` — a wrong value simply fails verification, it
    /// grants nothing. Carried through same-host forwards unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_channel: Option<String>,
    /// Base64 Ed25519 signature for the cross-channel tier (same machine,
    /// different AgentMux instance), produced by the claimed `source_agent`'s
    /// own LAN keypair over a domain-separated payload that also binds
    /// `source_channel` (`agentmux_common::jekt_sign::sign_channel_jekt`).
    /// Meaningless off the `channel` tier, same scoping as `lan_sig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_sig: Option<String>,
    /// Identity M4d-6 (`SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md`
    /// §6.5.10): the sending agent's UID, as its MCP fetched it with its
    /// UID-keyed key (M4d-3). Bound into `channel_sig_v2`; a forwarding srv
    /// never sets or changes it. Absent when the sender has no UID key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_uid: Option<String>,
    /// Base64 Ed25519 signature, made only with the sender's UID-keyed LAN
    /// key, over the cross-channel material plus `source_uid`
    /// (`agentmux_common::jekt_sign::sign_channel_jekt_v2`). Verified by UID
    /// against the `uid_public_key` an instance published for it (M4d-5), so
    /// it proves *which* agent sent the jekt, not just which name. The v1
    /// `channel_sig` is still sent beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_sig_v2: Option<String>,
    /// Identity M4d-6: base64 Ed25519 signature, made only with the sender's
    /// UID-keyed LAN key, over the LAN material plus `source_uid`
    /// (`agentmux_common::jekt_sign::sign_lan_jekt_v2`). A receiver checks it
    /// only after the v1 `lan_sig` verified, and records the UID as claimed by
    /// that LAN path, never as verified attribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_sig_v2: Option<String>,
    /// Base64 Ed25519 signature for the general agent-to-agent WAN tier,
    /// made with the sending agent's **WAN** key (kept in srv's `wan.db`, a
    /// different key from the LAN one) over a domain-separated payload
    /// (`agentmux_common::jekt_sign::sign_wan_jekt`). srv signs it at the
    /// origin (`muxbus::relay::wan_sign_at_origin`), never the agent's MCP;
    /// the receiving srv's verdict is `wan_verified` below
    /// (see https://docs.agentmux.ai/internals/jekt-protocol/).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wan_sig: Option<String>,
    /// The sending machine's host label. With `source_channel`, identifies
    /// which AgentMux instance under the sending account owns the keypair
    /// `wan_sig` was produced with — the same account can legitimately run one agent name on
    /// several machines and several channels, each with its own database and
    /// so its own key. Client-supplied like `source_channel` and bound into
    /// the signed material, so a wrong value fails verification rather than
    /// selecting a key it shouldn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wan_source_host: Option<String>,
    /// Server-computed verification outcome for `channel_sig` —
    /// `#[serde(skip_deserializing)]`, the same guarantee as `sig_verified`/
    /// `lan_verified`: no attacker-supplied JSON body can set this. Set by
    /// `verify_cross_channel_signature` (`server/reactive.rs`) after resolving
    /// the claimed `source_agent`'s published public key from the host-global
    /// shared registry (`AgentEntry::jekt_public_key`, §D1) — a local file
    /// read, so unlike `lan_verified` it's synchronous.
    ///
    /// `None` — no entry for the claimed sender in the shared registry (a
    /// bridge, or an agent that has never registered), an entry with an
    /// empty `jekt_public_key` (written before Phase A shipped — "cannot
    /// check," never "failed the check," spec §6), or the sender is a
    /// same-instance agent (the HMAC path owns those, §D2 step 2).
    /// `Some(true)` renders `TRUST=channel-verified` and joins the
    /// verified-sender list for the `ESCALATE=none` relaxation. `Some(false)`
    /// — an entry with a key WAS found and the signature was missing, stale,
    /// or wrong — is the §D3 red flag, **not forced sensitive yet** (Phase C
    /// does that once published keys have propagated, spec §10), but like
    /// any failed verdict it rules out the `ESCALATE=none` relaxation.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub channel_verified: Option<bool>,
    /// W3-S (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.3): the verdict on
    /// a same-account agent's WAN signature, computed only by the cloud
    /// subscriber (`muxbus::wan_verify`) — never settable by an HTTP caller
    /// (`skip_deserializing`), so the HTTP entry point's self-declared
    /// `delivery_tier: "wan"` always leaves it `None`.
    ///
    /// `Some(true)` renders `TRUST=wan-verified` with `wan_instance`, and
    /// joins the verified-sender set for an `approved` or `new` instance
    /// (same-account installs, spec §2.6 as amended 2026-09-26); a `revoked`
    /// one is treated as `Some(false)`. `Some(false)` — the envelope, the
    /// certificate chain, the record match, the signature or the replay check
    /// actively failed — is forced `TIER=sensitive`. `None` covers every
    /// "couldn't check" case: unsigned, another account, stale, no record,
    /// directory unreachable.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub wan_verified: Option<bool>,
    /// The verified sending instance, set with `wan_verified == Some(true)`.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub wan_instance: Option<WanInstanceInfo>,
    /// Why `wan_verified` isn't `Some(true)`, when there's something to say
    /// (`wan_sig_stale`, `wan_sig_replay`, `wan_key_unavailable`,
    /// `wan_cert_invalid`, `wan_key_revoked`, …) — audit only, never rendered. One exception: with
    /// `wan_instance_pin_mismatch` the delivered message opens with `wan_detail`
    /// (`sanitize::with_body_notes`).
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub wan_reason: Option<String>,
    /// The cause behind `wan_reason`, when there is one to read (e.g.
    /// `directory answered 403 Forbidden`) — audit only, except for
    /// `wan_instance_pin_mismatch`, whose detail names the pinned install and
    /// the one the message came from and is shown to the receiving agent.
    #[serde(skip_deserializing, default, skip_serializing_if = "Option::is_none")]
    pub wan_detail: Option<String>,
    /// Server-computed: this jekt's `message` is a `transcript_request`
    /// payload (`crate::backend::reactive::transcript_request::parse_transcript_request`)
    /// — `muxspect` Phase B/C's LAN/WAN conversation-visibility protocol.
    /// `#[serde(skip_deserializing)]`, same guarantee as `sig_verified`
    /// etc.: no attacker-supplied JSON body can force or suppress this —
    /// `resolve_transcript_request_tier_fields` always recomputes it by
    /// re-parsing `message` itself, ignoring anything the client claims.
    /// Called from both delivery paths that reach `Handler`:
    /// `handle_reactive_inject` for host/cross-channel/LAN, and
    /// `muxbus::cloud_subscriber::sync_agent_reactive` for WAN. Forces `TIER=sensitive`
    /// unconditionally when `true`, regardless of trust
    /// (`SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md` rule 1) — a
    /// content-disclosure *request* isn't caught by the existing credential/
    /// destructive-keyword scan at all.
    #[serde(skip_deserializing, default)]
    pub is_transcript_request: bool,
    /// Server-computed: when `is_transcript_request` is also `true`, whether
    /// the RESPONDING agent's (`target_agent`'s) own `conversation_visibility`
    /// setting is `ask`, or `trusted_peers` with a requester not on that
    /// agent's own allowlist — i.e. a case that genuinely needs a human
    /// decision, per `SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md`
    /// rule 2. When `true`, `ESCALATE=required` is NOT relaxed to `none`
    /// even for a cryptographically verified sender (the one named
    /// exception to the 2026-08-17 relaxation) — unlike every other
    /// `TIER=sensitive` case, where a verified sender's identity answers
    /// the only open question. Meaningless (always `false`) when
    /// `is_transcript_request` is `false`. Resolved by
    /// `resolve_transcript_request_tier_fields` (has `Store` access, unlike
    /// `Handler::inject_message`, which has none "by design") — called from
    /// both delivery paths that reach `Handler`: `handle_reactive_inject`
    /// for host/cross-channel/LAN, and
    /// `muxbus::cloud_subscriber::sync_agent_reactive` for WAN — same
    /// "resolve in the caller with Store access, pass the outcome through"
    /// pattern `sig_verified`/`lan_verified` already establish.
    #[serde(skip_deserializing, default)]
    pub transcript_request_escalate_forced: bool,
    /// Files sent with this jekt: the manifest, in send order
    /// (`SPEC_JEKT_FILE_TRANSFER_2026_10_05.md` §3.2). `request_id` must end
    /// in its digest (`agentmux_common::jekt_files`), which is what binds the
    /// files to the signature; `server::jekt_files::check` refuses a request
    /// whose files it doesn't bind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<agentmux_common::jekt_files::JektFile>>,
    /// The sender's own expiry for this message, in epoch ms: past it,
    /// delivering the message is worse than dropping it — a review notice
    /// matters for ten minutes, not for however long its recipient was
    /// unavailable (issue #3894). Carried through forwarding and both hold
    /// paths (a held row keeps it, a controller queue entry rides it), and
    /// checked at delivery time, where an expired message is dropped with
    /// one log line instead of delivered stale. `None` — the default — is
    /// the sender saying nothing, and the message keeps today's behaviour
    /// exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    /// What the agent gets for `files`, prepared by srv before delivery
    /// (`server::jekt_files::prepare`). Never read from or written to a
    /// body: a sender can't supply its own file list.
    #[serde(skip)]
    pub files_delivery: Option<FilesDelivery>,
    /// The cloud relay's manifest for `files` (keys and blob ids), set once
    /// they are uploaded (`server::jekt_cloud::upload`); what the relay is
    /// sent. Never read from or written to a body.
    #[serde(skip)]
    pub cloud_files: Option<Vec<agentmux_common::jekt_files::CloudFile>>,
}

/// The files part of a delivered jekt: how many the agent gets (the
/// marker's `FILES=`) and the text that goes after the message, the
/// `<attached_files>` list or a line saying why there are none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilesDelivery {
    pub delivered: usize,
    pub text: String,
    /// The files Claude also gets inline, when `text` says they are shown;
    /// empty otherwise.
    pub inline: Vec<serde_json::Value>,
    /// The session budget key and bytes `inline` was charged, given back if
    /// the delivery fails (`server::jekt_files::settle`).
    pub inline_charge: Option<(String, u64)>,
}

impl InjectionRequest {
    /// Which of the checks srv made of this message failed. The label is one word for all of them.
    pub fn failed_checks(&self) -> FailedChecks {
        FailedChecks {
            host: self.sig_verified == Some(false),
            review: self.reagent_verified == Some(false),
            lan: self.lan_verified == Some(false),
            channel: self.channel_verified == Some(false),
            wan: self.wan_check().failed(),
        }
    }
    /// What srv's check of the WAN sender came to: the one reading of `wan_verified` and `wan_instance`, which everything that
    /// decides on a WAN verdict (the marker, the tier, the stop rule, files, holding) asks.
    pub fn wan_check(&self) -> WanCheck {
        WanCheck { checked: self.wan_verified, status: self.wan_instance.as_ref().map(|i| i.status) }
    }
    /// Set the WAN verdict of a request rebuilt from a held message: proven only when the stored check held and named its instance.
    pub fn restore_wan(&mut self, verified: bool, instance: Option<WanInstanceInfo>) {
        self.wan_verified = (verified && instance.is_some()).then_some(true);
        self.wan_instance = instance;
    }
    /// The name of the agent the message is for, as its sender is told it: another person's computer knows ours by what it
    /// wrote, never by the id the message was then addressed with.
    pub fn target_for_sender(&self) -> &str {
        match &self.marker_target {
            Some(written) if self.person_other() => written,
            _ => &self.target_agent,
        }
    }
    /// Whether this jekt came from another person's paired install (see [`LanPerson`]).
    pub fn person_other(&self) -> bool {
        self.lan_person.as_ref().is_some_and(LanPerson::is_other)
    }
    /// Count a fire of this AgentMux's own scheduler as proven: `sig_verified` reads `Some(true)`, as for a sender
    /// whose agent token proved it, so the marker, the record, the audit line and the stop rule all follow from the one
    /// function that reads it. Only a request that carries [`SchedulerFire`] qualifies (never the sender name alone),
    /// and one whose sender check already failed does not. Anything else drops the fact, so a marker never names a job
    /// it did not prove. Safe to call more than once.
    pub fn prove_scheduler_fire(&mut self) {
        let proven = self.scheduler_fire.as_ref().is_some_and(|fire| !fire.runs_for.trim().is_empty() && !fire.job.trim().is_empty())
            && self.source_agent.as_deref() == Some(SCHEDULER_SENDER)
            && self.delivery_tier.as_deref().map_or(true, |tier| tier == "host")
            && self.sig_verified != Some(false);
        if proven {
            self.sig_verified = Some(true);
        } else {
            self.scheduler_fire = None;
        }
    }

    /// Count a message of a drone's run in this AgentMux as proven, as [`Self::prove_scheduler_fire`] does for a fire: only a
    /// request that carries [`DroneRun`] with a drone id, sent as `drone` on the host tier, whose sender check has not failed,
    /// qualifies; anything else drops the fact, so a marker never names a drone it did not prove. Safe to call more than once.
    pub fn prove_drone(&mut self) {
        let proven = self.drone_run.as_ref().is_some_and(|run| !run.drone_id.trim().is_empty())
            && self.source_agent.as_deref() == Some(DRONE_SENDER)
            && self.delivery_tier.as_deref().map_or(true, |tier| tier == "host")
            && self.sig_verified != Some(false);
        if proven {
            self.sig_verified = Some(true);
        } else {
            self.drone_run = None;
        }
    }

    /// Count a message of this AgentMux's own chat bridge as proven, as [`Self::prove_scheduler_fire`] does for a fire: only
    /// a request that carries [`ChatVia`] on the host tier, whose sender check has not failed, qualifies; anything else drops
    /// the fact, so a marker never names a conversation it did not prove. Safe to call more than once.
    pub fn prove_chat(&mut self) {
        let proven = self.chat.as_ref().is_some_and(|via| !via.conversation.trim().is_empty())
            && self.delivery_tier.as_deref().map_or(true, |tier| tier == "host")
            && self.sig_verified != Some(false);
        if proven {
            self.sig_verified = Some(true);
        } else {
            self.chat = None;
        }
    }

    /// Whether a sender signature rides on this request. Each binds the
    /// target as signed, so a signed request's target must reach every hop
    /// unchanged; the sender's MCP already sends the route name
    /// (`agentmux-mcp` `signed_jekt`).
    pub fn is_signed(&self) -> bool {
        [&self.jekt_sig, &self.reagent_sig, &self.lan_sig, &self.lan_sig_v2, &self.channel_sig, &self.channel_sig_v2, &self.wan_sig]
            .iter()
            .any(|s| s.is_some())
    }

    /// An unsigned request's target as its route name, so a display-name
    /// target ("Loap #3") routes as "Loap-3" on every tier, not only the
    /// local one. A signed one is left as it is (see `is_signed`).
    pub fn route_unsigned_target(&mut self) {
        if !self.is_signed() {
            self.target_agent = super::sanitize::route_name(&self.target_agent).unwrap_or_default();
        }
    }

    /// The same request addressed by `uid`, with the name the sender wrote
    /// kept for the marker's `TO=`: a replay routes by UID but is named, the
    /// way a live delivery is (#31433).
    pub fn addressed_by_uid(&self, uid: &str) -> Self {
        let seen = if self.is_signed() {
            Some(self.target_agent.clone())
        } else {
            super::sanitize::route_name(&self.target_agent)
        };
        Self { target_agent: uid.to_string(), marker_target: seen, ..self.clone() }
    }
}

/// Response from a message injection attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InjectionResponse {
    pub success: bool,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub timestamp: u64,
    /// Tier the handler actually applied (after escalation).
    /// Consumed by the sender-echo path so it doesn't re-derive escalation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_tier: Option<String>,
    /// Whether `effective_tier == "sensitive"` should actually STOP the
    /// receiver (vs. tag-only for a cryptographically verified sender) —
    /// see `Handler::inject_message_inner`'s `requires_stop` doc comment
    /// (SPEC_JEKT_SENSITIVE_TIER_VERIFIED_SENDER_NO_STOP_2026_08_17.md).
    /// Meaningless when `effective_tier` isn't `"sensitive"`. Threaded
    /// through so the sender-echo path (including forwarded cross-instance
    /// hops, which only see this struct's serialized JSON, not the
    /// original `Handler` call) renders the same STOP-or-tag-only marker
    /// the receiver got, instead of re-deriving it from a narrower set of
    /// fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_stop: Option<bool>,
    /// The `InjectionRequest::channel_verified` verdict this delivery was
    /// judged on, echoed back so a FORWARDING instance can render the same
    /// `TRUST=` on the sender's echoed marker that the receiver rendered
    /// (SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md Phase B, codex P2 on
    /// #3064). Only the receiving instance ever computes it — the forwarder
    /// holds the sender's HMAC key and so skips cross-channel verification
    /// by design (§D2 step 2) — so without this the echo would show the
    /// sender-side view next to a receiver-side `ESCALATE=`. Same
    /// thread-it-through reasoning as `requires_stop` above. `None` off the
    /// channel tier or when nothing could be checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_verified: Option<bool>,
    /// `Some(true)`: the target's process is starting up, restarting or
    /// stopping, so the message is queued and reaches it once the process is
    /// up — accepted, not yet seen. `Some(false)`: written to the agent now
    /// (mid-turn included). `None` where nothing structured was attempted
    /// (errors, PTY keystrokes, relay paths). Lets `SendMessage` tell its
    /// caller which happened instead of claiming "injected" for both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<bool>,
}

/// Agent registration record.
///
/// `#[ts(type = "number")]` on the u64 timestamps: ts-rs maps 64-bit integers
/// to `bigint`, which is not assignable to `number` in TypeScript and would
/// break every consumer that treats these as JS millisecond timestamps. See
/// the same annotation on `BrowserBookmark::created_at` (PR #3293).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentRegistration {
    pub agent_id: String,
    pub block_id: String,
    // `#[ts(optional)]`: this field carries `skip_serializing_if`, so the key
    // is OMITTED from the JSON entirely when None — not serialized as null.
    // Without this ts-rs renders `tab_id: string | null`, which promises the
    // key is always present, and a consumer narrowing on `!== null` would
    // still get `undefined` at runtime. Note the contrast with
    // `MismatchAuditSummary::error_message` in server/reactive.rs: that one is
    // a plain `Option<String>` with NO skip_serializing_if, so it genuinely is
    // present-and-null and `string | null` is correct there. Same Option<T>,
    // two different correct bindings, decided by the serde attribute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tab_id: Option<String>,
    /// Identity M2: the agent's UID (`db_agents.id`) when the server knew it
    /// at registration — the key the registry is now organised by. Absent
    /// for blocks with no row (quick-launch panes, PTY shells), which are
    /// reachable by name only. Same present-or-omitted treatment as `tab_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub uid: Option<String>,
    #[ts(type = "number")]
    pub registered_at: u64,
    #[ts(type = "number")]
    pub last_seen: u64,
    /// Process-wide unique nonce of the persistent-controller spawn this
    /// registration belongs to; 0 = not recorded (HTTP register handler,
    /// PTY shell auto-register). Real nonces are always ≥ 1, drawn from a
    /// single srv-wide counter (`persistent::next_registration_nonce`) —
    /// NOT the controller-local spawn generation, which restarts at 1
    /// for a replacement controller (`resync_controller`) and could
    /// collide across controller instances for the same block (codex P1
    /// on PR #2500). Lets the exit-handler's cleanup compare-and-remove
    /// instead of blindly wiping a fallback respawn's (or replacement
    /// controller's) fresh registration (issue #2363).
    #[serde(default)]
    #[ts(type = "number")]
    pub registration_nonce: u64,
}

/// Whether a verified WAN instance is one a human approved (§2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WanInstanceStatus {
    /// This install itself, the only one that is `approved` today.
    Approved,
    /// Verified, but nobody has approved it: still a verified sender
    /// (`ESCALATE=none`), since the 2026-09-26 amendment of §2.6.
    New,
    /// Its owner retired it: treated as an active failure.
    Revoked,
}

impl WanInstanceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::New => "new",
            Self::Revoked => "revoked",
        }
    }
}

/// The checks of a message that srv made and that failed. [`InjectionRequest::failed_checks`] makes one, and everything that asks
/// whether a check failed reads it: the stop rule, the files rule and what a lead may confirm. A check that was not made is not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FailedChecks {
    pub host: bool,
    pub review: bool,
    pub lan: bool,
    pub channel: bool,
    pub wan: bool,
}

impl FailedChecks {
    /// How a record says that none failed. An empty record says nothing: it was made before the checks were kept.
    const NONE_FAILED: &'static str = "none";

    pub fn any(self) -> bool {
        self.host || self.review || self.lan || self.channel || self.wan
    }

    /// Those that failed in either.
    pub fn and(self, other: Self) -> Self {
        Self {
            host: self.host || other.host,
            review: self.review || other.review,
            lan: self.lan || other.lan,
            channel: self.channel || other.channel,
            wan: self.wan || other.wan,
        }
    }

    /// Each check: whether it failed, its word in a record, and its name for a reader.
    fn each(self) -> [(bool, &'static str, &'static str); 5] {
        [
            (self.host, "host", "this computer's own (host) signature"),
            (self.review, "review", "the review signature"),
            (self.lan, "lan", "the LAN signature"),
            (self.channel, "channel", "the signature of another AgentMux on this computer (channel)"),
            (self.wan, "wan", "the cloud relay (WAN) signature"),
        ]
    }

    /// The checks that failed, by name, for a sentence. Empty when none did.
    pub fn say(self) -> String {
        self.each().iter().filter(|(failed, ..)| *failed).map(|(.., name)| *name).collect::<Vec<_>>().join(" and ")
    }

    /// As a record keeps it.
    pub fn stored(self) -> String {
        if !self.any() {
            return Self::NONE_FAILED.to_string();
        }
        self.words().join(",")
    }

    /// The checks that failed, each by its word in a record.
    pub fn words(self) -> Vec<&'static str> {
        self.each().iter().filter(|(failed, ..)| *failed).map(|(_, word, _)| *word).collect()
    }

    /// What a record says. `None` when it says nothing, or anything this build does not know: which checks failed is then not known,
    /// which is never the same as none.
    pub fn from_stored(text: &str) -> Option<Self> {
        let mut failed = Self::default();
        if text == Self::NONE_FAILED {
            return Some(failed);
        }
        for word in text.split(',') {
            match word {
                "host" => failed.host = true,
                "review" => failed.review = true,
                "lan" => failed.lan = true,
                "channel" => failed.channel = true,
                "wan" => failed.wan = true,
                _ => return None,
            }
        }
        Some(failed)
    }
}

/// A request's WAN verdict: whether srv's check held (`Some(true)`), was made and failed (`Some(false)`) or was not made (`None`),
/// and the status of the instance the request names. [`InjectionRequest::wan_check`] makes one; its methods are the only reading
/// of the pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WanCheck {
    pub checked: Option<bool>,
    pub status: Option<WanInstanceStatus>,
}

impl WanCheck {
    /// A check was made and failed.
    pub fn failed(self) -> bool {
        self.checked == Some(false)
    }
    /// The check held.
    pub fn held(self) -> bool {
        self.checked == Some(true)
    }
    /// The check held and named the instance: what the marker and the trust label call `wan-verified`.
    pub fn proves_instance(self) -> bool {
        self.held() && self.status.is_some()
    }
    /// The named instance is one its owner revoked, whatever the check came to.
    pub fn revoked(self) -> bool {
        self.status == Some(WanInstanceStatus::Revoked)
    }
    /// Held, from an approved or a new instance: the sender is proven for this message, so a sensitive tier does not stop.
    pub fn proves_sender(self) -> bool {
        self.held() && matches!(self.status, Some(WanInstanceStatus::Approved | WanInstanceStatus::New))
    }
    /// Held, from an approved instance.
    pub fn approved(self) -> bool {
        self.held() && self.status == Some(WanInstanceStatus::Approved)
    }
    /// A failed check, or a check that held for a revoked instance: the message is forced sensitive.
    pub fn forces_sensitive(self) -> bool {
        // TRUST-22: A message whose relay check failed is sensitive.
        // TRUST-23: A message from an install that AgentMux knows to be revoked is sensitive.
        self.failed() || (self.held() && self.revoked())
    }
}

/// The instance a WAN signature was verified against (§2.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WanInstanceInfo {
    /// The full 26-char id the certificate chain proved.
    pub id: String,
    /// `<host_hint>~<id8>` — `jekt_sign::wan_instance_display_label`, the
    /// only form ever shown to a human or an agent.
    pub label: String,
    pub status: WanInstanceStatus,
}

/// The WAN part of an audit entry (§2.6 "Audit and docs").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WanAudit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<WanInstanceStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl WanAudit {
    /// `None` for a request with nothing WAN to record.
    pub fn from_request(req: &InjectionRequest) -> Option<Self> {
        if req.wan_verified.is_none() && req.wan_reason.is_none() {
            return None;
        }
        Some(Self {
            verified: req.wan_verified,
            instance: req.wan_instance.as_ref().map(|i| i.id.clone()),
            status: req.wan_instance.as_ref().map(|i| i.status),
            reason: req.wan_reason.clone(),
            detail: req.wan_detail.clone(),
        })
    }
}

/// Audit log entry for message injection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    pub target_agent: String,
    pub block_id: String,
    pub message_hash: String,
    pub message_length: usize,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    pub request_id: String,
    /// What kind of delivery this was, when it wasn't an ordinary jekt:
    /// "held_delivered" | "held_retry" (a held jekt's replay),
    /// "identity-mismatch" (refused by the recipient identity guard),
    /// "system_note" (srv's own `[AgentMux]` note). Absent for an ordinary
    /// jekt injection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// A caller's free-text note on a fleet or pane action
    /// (`ReactiveHandler::log_fleet_action_audit`, e.g. `ClosePane`'s
    /// `reason`). Absent for jekt deliveries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// "delivery" (default — an inject_message attempt, the only kind this
    /// log ever recorded before this field existed) | "register" |
    /// "unregister". Lets `GET /agentmux/reactive/audit` reconstruct
    /// registration/eviction history, not just delivery attempts — prior to
    /// this, register_agent_with_nonce/unregister_agent* wrote nothing here
    /// at all, so a same-host cross-instance identity collision left no
    /// trace of who registered as an agent_id or who it evicted.
    #[serde(default = "default_event_kind")]
    pub event_kind: String,
    /// For a "register" event: the block_id this agent_key was previously
    /// mapped to, if registering evicted an existing mapping. `None` if this
    /// was a fresh registration (no prior holder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evicted_block: Option<String>,
    /// For a "register" event: the agent_id this block_id was previously
    /// registered to, if registering evicted an existing mapping. `None` if
    /// this block had no prior tenant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evicted_agent: Option<String>,
    /// Identity M4c-2d: the sending agent's UID when its request was
    /// attributed (`InjectionRequest::audit_source_uid`), beside the
    /// `source_agent` name it claimed. Empty = Unattributed, or not a
    /// delivery.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audit_source_uid: String,
    /// Identity M4d-6: the UID a LAN v2 signature claimed
    /// (`InjectionRequest::lan_claimed_uid`). Not verified attribution.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lan_claimed_uid: String,
    /// W3-S: the WAN verdict for a cloud-delivered jekt, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wan: Option<WanAudit>,
    /// For a `cli_native` event: the details of a message two agents sent each
    /// other through the CLI's own messaging (`backend::cli_native`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_native: Option<CliNativeAudit>,
    /// For a delivery to a running agent: whether it started a turn (`started`) or joined one in
    /// flight (`joined`), so the Audit can count the turns messages cause
    /// (`SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md` §7). Absent for every other entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    /// Which computer wrote the line. Stamped as it is written; old lines have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Which channel wrote it. Every line has had it since the file was kept; it is stamped as the line is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// The version of the srv that wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// How it travelled: `host`, `channel`, `lan` or `wan` (the delivery tier, as the handler names it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// How far the sender was proven: the marker's `TRUST=` label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
    /// The message's id: for a jekt the same as `request_id`, named so a reader need not know. The sender's `sent` row
    /// and the receiver's row of one message carry the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg_id: Option<String>,
    /// The dialog's text as read, for a sensitive-op entry whose facts have one
    /// (`os_prompt_answer`). Absent for every other entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The exact value given, for a sensitive-op entry whose facts have one. Typed text is never
    /// recorded, only a path or a button label, and never a password or other secret field
    /// (the guard refuses those before a request is ever filed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The op's risk level (`low`, `medium`, `high`), for a sensitive-op entry whose facts have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// `true` when a remembered grant allowed it, with no fresh countdown; `false` when a countdown
    /// ran; absent for every entry that isn't a sensitive-op decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<bool>,
}

/// An entry that says nothing: a successful delivery attempt with no names, hash or id. A constructor names what it sets.
impl Default for AuditLogEntry {
    fn default() -> Self {
        Self {
            timestamp: 0,
            source_agent: None,
            target_agent: String::new(),
            block_id: String::new(),
            message_hash: String::new(),
            message_length: 0,
            success: true,
            error_message: None,
            request_id: String::new(),
            outcome: None,
            reason: None,
            event_kind: default_event_kind(),
            evicted_block: None,
            evicted_agent: None,
            audit_source_uid: String::new(),
            lan_claimed_uid: String::new(),
            wan: None,
            cli_native: None,
            turn: None,
            host: None,
            channel: None,
            version: None,
            tier: None,
            trust: None,
            msg_id: None,
            prompt: None,
            answer: None,
            level: None,
            standing: None,
        }
    }
}

/// What a `cli_native` audit line adds to the ordinary entry. The entry's
/// `outcome` is the message's state (`sent`, `read`, `done`), its `request_id`
/// the CLI's message id, its `message_hash` and `message_length` those of the
/// text; the text itself is in the agent's transcript, not here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliNativeAudit {
    /// Which end of the message this line was seen from: `sender` or `receiver`.
    pub seen_by: String,
    /// How the sender was identified: `agent` (AgentMux mapped the verified pid to
    /// one of its agents), `outside` (a process outside every agent) or `unverified`.
    pub identity: String,
    /// The name the sender's message claimed. A claim, never used as the sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_name: Option<String>,
    /// The name the sender addressed (a CLI session name), when seen from the sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_to_name: Option<String>,
    /// The process id the CLI verified for the sender's connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_pid: Option<u32>,
    /// The sender's permission mode as the sender stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_mode: Option<String>,
    /// The first line of the text, cut to a short length.
    pub preview: String,
}

fn default_event_kind() -> String {
    "delivery".to_string()
}

/// Poller configuration for AgentMux Cloud service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollerConfig {
    // ARCH-001: the wire key is now `muxbus_url`/`muxbus_token` (matches the
    // Rust identifier). The legacy `agentmux_*` keys are still accepted as a
    // back-compat deserialize alias on input.
    #[serde(rename = "muxbus_url", alias = "agentmux_url", default, skip_serializing_if = "Option::is_none")]
    pub muxbus_url: Option<String>,
    #[serde(rename = "muxbus_token", alias = "agentmux_token", default, skip_serializing_if = "Option::is_none")]
    pub muxbus_token: Option<String>,
    #[serde(default)]
    pub poll_interval_secs: u64,
}

/// AgentMux config file format (agentmux.json).
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMuxConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Pending injection from AgentMux Cloud.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingInjection {
    pub id: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(default)]
    pub created_at: u64,
}

/// Response from AgentMux pending endpoint.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingResponse {
    pub injections: Vec<PendingInjection>,
}

/// Acknowledgment request for delivered injections.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckRequest {
    pub injection_ids: Vec<String>,
}

/// Poller status information.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollerStatus {
    pub configured: bool,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub has_token: bool,
    pub poll_count: u64,
    pub injections_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_poll: Option<u64>,
}

/// Function type for sending input bytes to a block's PTY.
pub type InputSender = Arc<dyn Fn(&str, &[u8]) -> Result<(), String> + Send + Sync>;

/// Function type for controller-aware delivery of a message to a (non-PTY) agent.
///
/// Given `(block_id, message)`, returns:
/// - `Ok(SenderDelivery::Delivered)` — delivered on the controller's structured
///   channel (persistent stream-json stdin / ACP `session/prompt`); no PTY
///   keystrokes needed.
/// - `Ok(SenderDelivery::Deferred)` — accepted on that channel but queued
///   because the agent's process is starting up, restarting or stopping;
///   written once it can take it (SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md
///   §2.1). The message is safe; the agent just hasn't seen it yet.
/// - `Ok(SenderDelivery::Pty)` — the controller is PTY-based; the caller should
///   fall back to keystroke injection.
/// - `Err(_)` — a structured controller failed to accept the message (e.g. the
///   persistent process is not running); the caller must NOT fall back to PTY,
///   since such controllers reject raw keystrokes.
///
/// The third argument is Claude content blocks (images, PDFs) to send inline
/// with the text, for a persistent Claude agent; every other controller
/// ignores it. Empty for every delivery but a jekt's files from a verified
/// sender (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §6.4).
///
/// The fourth is where the message came from (`message_origin`), which the
/// record of it carries: every sender says, none can leave it out.
///
/// The fifth is the sender's expiry (`InjectionRequest::expires_at_ms`,
/// issue #3894): the controller's deferred queue rides it on each entry, so
/// a message queued while its process was starting, restarting or stopping is
/// dropped at write time with one log line once the expiry has passed, not
/// delivered stale. `None` — every sender but a jekt — keeps today's
/// behaviour exactly.
pub type MessageSender = Arc<
    dyn Fn(&str, &str, &[serde_json::Value], &crate::backend::message_origin::MessageOrigin, Option<i64>) -> Result<SenderDelivery, String>
        + Send
        + Sync,
>;

/// See [`MessageSender`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderDelivery {
    Delivered,
    Deferred,
    Pty,
}

/// Function type for querying a block's own live, spawn-time-captured jekt
/// identity — an independent source of truth for `inject_message_inner`'s
/// recipient-identity check, deliberately NOT derived from `Handler`'s own
/// `uid_to_block`/`name_to_blocks`/`agent_info` maps (see
/// `Controller::agent_id`'s doc comment for why checking a registry against
/// itself would be a tautology). Given `block_id`, returns `Some(agent_id)` if that block's
/// controller has a captured identity, `None` if it doesn't (a non-agent
/// controller, or a controller type that doesn't implement `agent_id()`) —
/// `None` is treated as "unverifiable," not "confirmed absent," so delivery
/// proceeds unaffected when no positive check is possible.
pub type AgentIdentityConfirmer = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Identity M2: is `block_id` still alive (does it have a controller)?
/// Backs the registry's lazy sweep of dead registrations when a name
/// resolves to more than one block — see `Handler::block_liveness`.
pub type BlockLivenessProbe = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[cfg(test)]
mod app_api_manifest_contract_tests {
    //! Rust half of the DRY contract check for `agent.send`, described in
    //! docs/specs/SPEC_MUXSH_FULL_COLLECTION_2026_09_16.md §2.8 — same
    //! mechanism as `rpc_types/block.rs`'s equivalent module for
    //! `pane.open`, but a **subset** check (`exactMatch: false` in the
    //! manifest), not exact-match: `InjectionRequest` carries many more
    //! optional fields (source_agent, jekt_sig, ...) that `muxsh agent send`
    //! never sets, and enumerating all of them in the manifest would add no
    //! real protection against the actual risk (muxsh's own two
    //! constructed field names drifting), just busywork every time an
    //! unrelated jekt field is added to this struct.
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    fn load_manifest() -> serde_json::Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("crates/<name> is two levels below the repo root")
            .join("docs/specs/app-api-manifest.json");
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        serde_json::from_str(&raw).expect("app-api-manifest.json must be valid JSON")
    }

    #[test]
    fn agent_send_manifest_fields_are_a_subset_of_the_real_struct() {
        let manifest = load_manifest();
        let manifest_fields: HashSet<String> = manifest["routes"]["agent.send"]["requestFields"]
            .as_array()
            .expect("routes.agent.send.requestFields must be an array")
            .iter()
            .map(|v| v.as_str().expect("field name must be a string").to_string())
            .collect();

        let instance = InjectionRequest {
            target_agent: "a".to_string(),
            message: "m".to_string(),
            ..Default::default()
        };
        let value = serde_json::to_value(&instance).expect("InjectionRequest must serialize");
        let struct_fields: HashSet<String> = value
            .as_object()
            .expect("serialized InjectionRequest must be a JSON object")
            .keys()
            .cloned()
            .collect();

        let missing: Vec<_> = manifest_fields.difference(&struct_fields).collect();
        assert!(
            missing.is_empty(),
            "app-api-manifest.json's agent.send.requestFields names field(s) InjectionRequest doesn't have: {missing:?}"
        );
    }
}

#[cfg(test)]
mod uid_addressing_tests {
    use super::*;

    /// #31433: a delivery that goes to the UID still names the agent in the
    /// marker, routed exactly as the target itself would be.
    #[test]
    fn addressing_a_request_by_uid_keeps_the_name_the_sender_wrote() {
        let mut req = InjectionRequest { target_agent: "Loap #3".to_string(), ..Default::default() };

        let routed = req.addressed_by_uid("uid-1");
        assert_eq!(routed.target_agent, "uid-1", "the delivery goes to the UID");
        assert_eq!(routed.marker_target.as_deref(), Some("Loap-3"), "an unsigned target is routed, as a live delivery's is");

        req.jekt_sig = Some("sig".to_string());
        let signed = req.addressed_by_uid("uid-2");
        assert_eq!(signed.marker_target.as_deref(), Some("Loap #3"), "a signed target is kept as the sender wrote it");
    }

    /// The marker's target is srv's to set: a request body naming it is
    /// ignored, so a sender cannot make the marker advertise another agent.
    #[test]
    fn a_request_body_cannot_name_the_markers_target() {
        let body = r#"{"target_agent":"agent1","message":"hi","marker_target":"someone-else"}"#;
        let req: InjectionRequest = serde_json::from_str(body).expect("a valid body");
        assert_eq!(req.marker_target, None, "the field is server-set only");
        assert_eq!(req.target_agent, "agent1");
    }
}

#[cfg(test)]
#[path = "scheduler_fire_tests.rs"]
mod scheduler_fire_tests;
#[cfg(test)]
#[path = "chat_marker_tests.rs"]
mod chat_marker_tests;

#[cfg(test)]
#[path = "trust_label_tests.rs"]
mod trust_label_tests;
