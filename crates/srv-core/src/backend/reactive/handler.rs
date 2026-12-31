// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::collections::HashMap;
use std::sync::OnceLock;

use super::sanitize::{format_injected_message, is_sensitive_message, sanitize_message, validate_agent_id, Marker};
use super::types::*;
use super::{now_unix_millis, AUDIT_LOG_MAX, RATE_LIMIT_MAX};

pub(super) use super::rate_limiter::RateLimiter;

#[path = "former_slug.rs"]
pub mod former_slug;
pub use former_slug::FormerSlugResolver;
pub use former_slug::{former_slug_claim, refuse_former_slug_sender, renamed};

// ---- Handler ----

/// Core reactive messaging handler.
///
/// Manages agent registrations, rate limiting, message injection,
/// and audit logging.
pub struct Handler {
    // ---- Identity M2 (SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md
    // §4.4): identity is the key, names are typed bindings. ----
    //
    /// The key, when known: the agent's UID (`db_agents.id`) → its block.
    /// One-to-one — a UID registering on a new block evicts its old one
    /// (a respawn). Empty for blocks the server has no row for (quick-launch
    /// panes, PTY shells), which are then reachable by name only.
    uid_to_block: HashMap<String, String>,
    pub(super) block_to_uid: HashMap<String, String>,
    /// A stored agent's UID → the reserved names it had when srv started, which it keeps (`reserved_names::kept_names`).
    pub(super) reserved_kept: HashMap<String, Vec<String>>,
    /// Lowercased name → every block bound to it. A name may hold several
    /// blocks for the first time: two agents whose names collide both stay
    /// registered (today one silently evicts the other), and delivery to
    /// that name is refused with the candidates instead of guessed (§5.2).
    name_to_blocks: HashMap<String, Vec<String>>,
    /// A block's own names, typed — see [`NameBindings`].
    block_names: HashMap<String, NameBindings>,
    /// Keyed by block id (was: by lowercased name). `agent_id` in the record
    /// is the block's *display* binding.
    agent_info: HashMap<String, AgentRegistration>,
    input_sender: Option<InputSender>,
    /// Controller-aware delivery for non-PTY agents (persistent stream-json / ACP).
    /// When set, it is tried before the PTY keystroke path so messages reach (and
    /// steer) agents that have no terminal. See `set_message_sender`.
    pub(super) message_sender: Option<MessageSender>,
    pub(super) copy_keeper: Option<super::queued_copy::CopyKeeper>,
    /// Queries a resolved delivery target's own live identity before
    /// delivering, as a check independent of this handler's own
    /// `uid_to_block` / `name_to_blocks` registry. See
    /// `AgentIdentityConfirmer`'s doc comment and
    /// `set_agent_identity_confirmer`.
    agent_identity_confirmer: Option<AgentIdentityConfirmer>,
    /// Same shape as `agent_identity_confirmer`, but backed by
    /// `Controller::stable_agent_id()` (the frozen `AGENTMUX_AGENT_ID`)
    /// instead of `Controller::agent_id()` (the live, renameable display
    /// name). Checked as an alternative match in `inject_message_inner`'s
    /// #2695 identity check — a jekt addressed to the stable name would
    /// otherwise always fail once the display binding has moved on
    /// post-rename. See `NameBindings::stable`.
    stable_agent_identity_confirmer: Option<AgentIdentityConfirmer>,
    /// The display name the pane's agent record has now, a third source for the same check. After a rename and a respawn, an
    /// idle controller still answers the old slug until a turn refreshes it, and a message to the new name, refused as a
    /// mismatch, would never start that turn.
    display_identity_confirmer: Option<AgentIdentityConfirmer>,
    /// Identity M2: backed by `Controller::stable_agent_uid()`. Consulted
    /// ONLY when the target resolved by UID, and `None` is "unverifiable"
    /// (delivery proceeds) — never combined with the two name confirmers
    /// above. A registered-but-unspawned persistent agent has a live name
    /// (`set_agent_id` is called without a spawn) but no UID yet; running a
    /// UID target through the name check would reject it as a mismatch
    /// before the start-on-delivery fall-through could run (spec §4.4.3,
    /// revision 4.0's P0).
    uid_identity_confirmer: Option<AgentIdentityConfirmer>,
    /// Identity M2: is this block still alive (has a controller)? The
    /// garbage collector that replaces name eviction (spec §4.4.4 Q9):
    /// when a name resolves to several blocks, the dead ones are swept
    /// before ambiguity is decided. `None` (tests) treats every block as
    /// live.
    block_liveness: Option<BlockLivenessProbe>,
    /// Tries an unbound name as a display name's route or a former name (`former_slug.rs`).
    alias_resolvers: former_slug::AliasResolvers,
    pub(super) audit_log: Vec<AuditLogEntry>,
    pub(super) heard: super::heard::Heard,
    /// The UID of the delivery in flight (`InjectionRequest::audit_source_uid`),
    /// copied onto every audit entry it writes. Set and restored around one
    /// `inject_message_inner` call, under this handler's mutex, so no other delivery can see it.
    pub(super) delivery_source_uid: String,
    /// The WAN verdict of the delivery in flight (W3-S audit), copied onto its
    /// audit entries. Same set-and-restore discipline as `delivery_source_uid`.
    pub(super) delivery_wan: Option<super::types::WanAudit>,
    /// The LAN-claimed UID of the delivery in flight (identity M4d-6), same
    /// set-and-restore discipline.
    pub(super) delivery_lan_claimed_uid: String,
    /// Whether the delivery in flight started a turn or joined one (`started` / `joined`); the
    /// next entry `log_audit` writes takes it.
    pub(super) delivery_turn: Option<&'static str>,
    /// The tier and trust label of the delivery in flight (`sanitize::delivery_how`); set and restored like `delivery_wan`.
    pub(super) delivery_how: Option<(String, String)>,
    rate_limiter: RateLimiter,
    include_source_in_message: bool,
}

#[path = "name_bindings.rs"]
pub mod name_bindings;
#[path = "deliver_steps.rs"]
pub mod deliver_steps;
pub use name_bindings::NameBindings;

/// What a by-name unregister did (identity M2, spec §4.4.4 Q7). A name held
/// by several live blocks is refused, never silently no-op'd as success.
#[derive(Debug, Clone)]
pub enum UnregisterOutcome {
    Removed {
        block_id: String,
        /// Every name the block was bound under, so the caller can tear
        /// down name-keyed side state (file registry, cloud subscription)
        /// for each of them, not just the display name.
        names: Vec<String>,
    },
    NotFound,
    Ambiguous(Vec<AgentRegistration>),
}

/// What a read-only name lookup found (identity M2) — see
/// [`Handler::lookup_by_name`].
#[derive(Debug, Clone)]
pub enum LookupOutcome {
    One(AgentRegistration),
    Ambiguous(Vec<AgentRegistration>),
    NotFound,
}

/// How `inject_message_inner` resolved its target (spec §4.4.3).
pub(super) enum TargetResolution {
    Uid(String),
    Name(String),
    /// A slug the agent `uid` was renamed from, which it answers to by UID.
    FormerSlug { block: String, uid: String },
    Ambiguous(Vec<AgentRegistration>),
    NotFound,
}

/// Human-readable candidate list for an ambiguity refusal — the §5.2 shape:
/// enough for a model to retry by UID and for a human to act on.
fn describe_candidates(candidates: &[AgentRegistration]) -> String {
    candidates
        .iter()
        .map(|c| {
            format!(
                "uid={} block={} name={}",
                c.uid.as_deref().unwrap_or("none"),
                c.block_id,
                c.agent_id
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl Handler {
    /// Create a new handler without an input sender.
    /// Call `set_input_sender` before injecting messages.
    pub fn new() -> Self {
        Self {
            uid_to_block: HashMap::new(),
            block_to_uid: HashMap::new(),
            reserved_kept: HashMap::new(),
            name_to_blocks: HashMap::new(),
            block_names: HashMap::new(),
            agent_info: HashMap::new(),
            input_sender: None,
            message_sender: None,
            copy_keeper: None,
            agent_identity_confirmer: None,
            stable_agent_identity_confirmer: None,
            display_identity_confirmer: None,
            uid_identity_confirmer: None,
            block_liveness: None,
            alias_resolvers: Default::default(),
            audit_log: Vec::with_capacity(AUDIT_LOG_MAX),
            heard: Default::default(),
            delivery_source_uid: String::new(),
            delivery_wan: None,
            delivery_lan_claimed_uid: String::new(),
            delivery_turn: None,
            delivery_how: None,
            rate_limiter: RateLimiter::new(RATE_LIMIT_MAX),
            include_source_in_message: false,
        }
    }

    /// Set the input sender function for message injection.
    pub fn set_input_sender(&mut self, sender: InputSender) {
        self.input_sender = Some(sender);
    }

    /// Set the controller-aware message sender. When present, `inject_message`
    /// tries it first: persistent stream-json and ACP agents receive a structured
    /// message on their live channel (mid-turn steering); PTY-based agents report
    /// back so injection falls through to the keystroke path.
    pub fn set_message_sender(&mut self, sender: MessageSender) {
        self.message_sender = Some(sender);
    }

    /// Set the agent-identity confirmer used by `inject_message_inner` to
    /// double-check a resolved delivery target against its own live,
    /// spawn-time-captured identity before delivering. Optional — if never
    /// set, delivery proceeds exactly as before this check existed (fail-open).
    pub fn set_agent_identity_confirmer(&mut self, confirmer: AgentIdentityConfirmer) {
        self.agent_identity_confirmer = Some(confirmer);
    }

    /// See `stable_agent_identity_confirmer`'s field doc comment.
    pub fn set_stable_agent_identity_confirmer(&mut self, confirmer: AgentIdentityConfirmer) {
        self.stable_agent_identity_confirmer = Some(confirmer);
    }

    /// See `uid_identity_confirmer`'s field doc comment (identity M2).
    pub fn set_uid_identity_confirmer(&mut self, confirmer: AgentIdentityConfirmer) {
        self.uid_identity_confirmer = Some(confirmer);
    }

    /// See `block_liveness`'s field doc comment (identity M2).
    pub fn set_block_liveness(&mut self, probe: BlockLivenessProbe) {
        self.block_liveness = Some(probe);
    }

    /// Set whether to include source agent prefix in injected messages.
    #[allow(dead_code)]
    pub fn set_include_source(&mut self, include: bool) {
        self.include_source_in_message = include;
    }

    /// Register an agent with a block.
    /// Name-only registration. Every production site now goes through
    /// [`register_agent_full`] with its UID and counter site; this is the
    /// test-facing form (and the shape the pre-M2 API had).
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn register_agent(
        &mut self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
    ) -> Result<(), String> {
        self.register_agent_full(
            agent_id,
            block_id,
            tab_id,
            0,
            None,
            None,
            "registration.no_uid.unspecified",
        )
    }

    /// [`register_agent`] with the nonce of the spawn that registers, for [`unregister_block_if_nonce`] (#2363). `alias` becomes the
    /// block's stable name ([`NameBindings::stable`]): a message to `AGENTMUX_AGENT_ID` still arrives after a rename.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn register_agent_with_nonce(
        &mut self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        alias: Option<&str>,
    ) -> Result<(), String> {
        self.register_agent_full(
            agent_id,
            block_id,
            tab_id,
            registration_nonce,
            alias,
            None,
            "registration.no_uid.unspecified",
        )
    }

    /// The full registration: `display` and `stable` are the block's names, `uid` its identity when known, `no_uid_counter` what to
    /// count when it isn't. An agent is displaced by its identity, never by its name:
    /// - a `uid` that another block has: that block goes (a respawn);
    /// - a name that another block has: both stay, unless neither has a uid;
    /// - a block that has a uid keeps it when it registers again without one, because one failed read must not lose a live agent.
    // Eight parameters: each is optional on its own, and a struct would only move the same names to every call.
    #[allow(clippy::too_many_arguments)]
    pub fn register_agent_full(
        &mut self,
        display: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        stable: Option<&str>,
        uid: Option<&str>,
        no_uid_counter: &'static str,
    ) -> Result<(), String> {
        // A display name that isn't a valid id ("Loap #3") binds by route name.
        let display = &super::sanitize::registrable_id(display).ok_or_else(|| format!("invalid agent ID: {display}"))?;
        crate::backend::reserved_names::check_registration(display, stable, uid.and_then(|u| self.reserved_kept.get(u)).map_or(&[], Vec::as_slice))?;
        let stable = stable.filter(|s| validate_agent_id(s));
        let uid = uid.map(str::trim).filter(|u| !u.is_empty() && validate_agent_id(u));

        let mut evicted_block: Option<String> = None;
        let mut evicted_agent: Option<String> = None;

        // 1. Identity eviction: this UID on a different block is a respawn.
        if let Some(uid) = uid {
            if let Some(old) = self.uid_to_block.get(uid).cloned() {
                if old != block_id {
                    evicted_agent = self.block_names.get(&old).map(|n| n.display.clone());
                    self.remove_block_bindings(&old);
                    evicted_block = Some(old);
                }
            }
        }

        // 2. This block's effective UID: supplied, else whatever it already
        //    had (sticky). A block that changes UID — rare: a reconfigured
        //    pane, or a pane reused for a different agent whose spawn env
        //    now carries the new row's id — drops its OLD `uid_to_block`
        //    entry here, otherwise a delivery addressed to the old UID would
        //    still resolve to this block and then fail the UID confirmer as
        //    a spurious mismatch instead of a clean not-found (ReAgent P2 on
        //    PR #3560).
        let effective_uid: Option<String> = uid
            .map(str::to_string)
            .or_else(|| self.block_to_uid.get(block_id).cloned());
        if let (Some(new_uid), Some(old_uid)) = (uid, self.block_to_uid.get(block_id).cloned()) {
            if old_uid != new_uid {
                tracing::info!(
                    block_id = %block_id,
                    old_uid = %old_uid,
                    new_uid = %new_uid,
                    "reactive: block re-registered under a different uid — dropping the old uid mapping (identity M2)"
                );
                if self
                    .uid_to_block
                    .get(&old_uid)
                    .is_some_and(|b| b == block_id)
                {
                    self.uid_to_block.remove(&old_uid);
                }
            }
        }
        if effective_uid.is_none() {
            crate::backend::agent_resolve::record_uid_fallback(no_uid_counter);
        }

        // 3. Name eviction — only when neither side has a UID (today's
        //    semantics, counted). Two identified agents sharing a name both
        //    stay; delivery to that name is then refused with candidates.
        let prev = self.block_names.get(block_id).cloned();
        let new_keys: Vec<String> = {
            let mut k = vec![display.to_lowercase()];
            if let Some(s) = stable {
                let s = s.to_lowercase();
                if !k.contains(&s) {
                    k.push(s);
                }
            }
            k
        };
        if effective_uid.is_none() {
            for key in &new_keys {
                let others: Vec<String> = self
                    .name_to_blocks
                    .get(key)
                    .map(|v| v.iter().filter(|b| b.as_str() != block_id).cloned().collect())
                    .unwrap_or_default();
                for other in others {
                    if self.block_to_uid.contains_key(&other) {
                        continue;
                    }
                    if evicted_agent.is_none() {
                        evicted_agent = self.block_names.get(&other).map(|n| n.display.clone());
                    }
                    self.remove_block_bindings(&other);
                    if evicted_block.is_none() {
                        evicted_block = Some(other);
                    }
                    crate::backend::agent_resolve::record_uid_fallback("registration.name_evicted_no_uid");
                }
            }
        }

        // 4. Replace the display binding; set or keep the stable one.
        let stable_final: Option<String> = stable.map(str::to_string).or_else(|| prev.as_ref().and_then(|p| p.stable.clone()));
        if let Some(prev) = &prev {
            for key in prev.keys() {
                self.unbind_name(&key, block_id);
            }
            if prev.display.to_lowercase() != display.to_lowercase() && evicted_agent.is_none() {
                evicted_agent = Some(prev.display.clone());
            }
        }
        let bindings = NameBindings {
            display: display.to_string(),
            stable: stable_final,
        };
        for key in bindings.keys() {
            self.bind_name(&key, block_id);
        }
        self.block_names.insert(block_id.to_string(), bindings);
        if let Some(u) = &effective_uid {
            self.uid_to_block.insert(u.clone(), block_id.to_string());
            self.block_to_uid.insert(block_id.to_string(), u.clone());
            super::held_notes::adopt_waiting(u, block_id);
        }

        let now = now_unix_millis();
        self.agent_info.insert(
            block_id.to_string(),
            AgentRegistration {
                agent_id: display.to_string(),
                block_id: block_id.to_string(),
                tab_id: tab_id.map(|s| s.to_string()),
                registered_at: now,
                last_seen: now,
                registration_nonce,
                uid: effective_uid,
            },
        );

        self.log_audit_registration(
            "register",
            display,
            block_id,
            evicted_block.as_deref(),
            evicted_agent.as_deref(),
        );
        super::registered(block_id);

        Ok(())
    }

    fn bind_name(&mut self, key: &str, block_id: &str) {
        let blocks = self.name_to_blocks.entry(key.to_string()).or_default();
        if !blocks.iter().any(|b| b == block_id) {
            blocks.push(block_id.to_string());
        }
    }

    fn unbind_name(&mut self, key: &str, block_id: &str) {
        if let Some(blocks) = self.name_to_blocks.get_mut(key) {
            blocks.retain(|b| b != block_id);
            if blocks.is_empty() {
                self.name_to_blocks.remove(key);
            }
        }
    }

    /// Drop every trace of `block_id` — names, UID, record. No audit entry;
    /// callers log with the context they have.
    fn remove_block_bindings(&mut self, block_id: &str) {
        if let Some(names) = self.block_names.remove(block_id) {
            for key in names.keys() {
                self.unbind_name(&key, block_id);
            }
        }
        if let Some(uid) = self.block_to_uid.remove(block_id) {
            if self.uid_to_block.get(&uid).is_some_and(|b| b == block_id) {
                self.uid_to_block.remove(&uid);
            }
        }
        self.agent_info.remove(block_id);
    }

    /// Blocks bound to `key` (lowercased name) that are still alive, per the
    /// liveness probe. Read-only: does not sweep. `None` probe = all live.
    fn live_blocks_for_key(&self, key: &str) -> Vec<String> {
        let Some(blocks) = self.name_to_blocks.get(key) else {
            return Vec::new();
        };
        match &self.block_liveness {
            Some(probe) => blocks.iter().filter(|b| probe(b)).cloned().collect(),
            None => blocks.clone(),
        }
    }

    /// Does any live block hold `name` (case-insensitive, like the cloud
    /// subscription's keys)? An exit's own nonce check can't answer this:
    /// it reports `false` both when a newer spawn owns the registration and
    /// when nobody holds it any more.
    pub fn has_live_name(&self, name: &str) -> bool {
        !self.live_blocks_for_key(&name.to_lowercase()).is_empty()
    }

    /// Is `block_id` alive per the liveness probe? `None` probe = live.
    fn is_live(&self, block_id: &str) -> bool {
        self.block_liveness
            .as_ref()
            .is_none_or(|probe| probe(block_id))
    }

    /// Drop a registration whose block has no controller (spec §4.4.4 Q9).
    fn sweep_dead(&mut self, block_id: &str) {
        let display_name = self
            .block_names
            .get(block_id)
            .map(|n| n.display.clone())
            .unwrap_or_default();
        tracing::info!(
            block_id = %block_id,
            name = %display_name,
            "reactive: sweeping dead registration while resolving a contested name (identity M2)"
        );
        self.remove_block_bindings(block_id);
        self.log_audit_registration("swept", &display_name, block_id, None, None);
        crate::backend::agent_resolve::record_uid_fallback("registry.swept_dead");
    }

    /// The one block a UID or name means; `Err` with the blocks when several live ones have the name. Whether a block is alive is
    /// asked only then: one that is between two controllers must not read as not found, which would forward a message for it to
    /// other instances. A former slug answers only with `former`, for a delivery.
    fn read_resolve(&self, target: &str, former: bool) -> Result<Option<String>, Vec<String>> {
        if let Some(block) = self
            .uid_to_block
            .get(target)
            .or_else(|| self.uid_to_block.get(&target.to_lowercase()))
        {
            return Ok(Some(block.clone()));
        }
        let key = target.to_lowercase();
        let blocks = self.name_to_blocks.get(&key).cloned().unwrap_or_default();
        match blocks.len() {
            0 => Ok(former.then(|| self.delivery_alias_block(&key)).flatten().map(|(block, _)| block)),
            1 => Ok(Some(blocks[0].clone())),
            _ => {
                let live: Vec<String> = blocks.into_iter().filter(|b| self.is_live(b)).collect();
                match live.len() {
                    0 => Ok(None),
                    1 => Ok(Some(live[0].clone())),
                    _ => Err(live),
                }
            }
        }
    }

    /// Resolve a delivery target (spec §4.4.3): UID first, then a name held
    /// by exactly one live block — sweeping dead candidates only when the
    /// name is contested (§4.4.4 Q9) — refusing an ambiguous name with its
    /// candidates rather than guessing. Counts what it did (§9.2).
    pub(super) fn resolve_target(&mut self, target: &str) -> TargetResolution {
        if let Some(block) = self
            .uid_to_block
            .get(target)
            .or_else(|| self.uid_to_block.get(&target.to_lowercase()))
        {
            return TargetResolution::Uid(block.clone());
        }
        let key = target.to_lowercase();
        let blocks = self.name_to_blocks.get(&key).cloned().unwrap_or_default();
        if blocks.is_empty() {
            return self.former_slug_target(&key, target);
        }
        let live: Vec<String> = if blocks.len() == 1 {
            blocks
        } else {
            let mut live = Vec::with_capacity(blocks.len());
            for block in blocks {
                if self.is_live(&block) {
                    live.push(block);
                } else {
                    self.sweep_dead(&block);
                }
            }
            live
        };
        match live.len() {
            0 => TargetResolution::NotFound,
            1 => {
                crate::backend::agent_resolve::record_uid_fallback("delivery.resolved_by_name");
                TargetResolution::Name(live.into_iter().next().unwrap())
            }
            _ => {
                crate::backend::agent_resolve::record_uid_fallback("delivery.ambiguous");
                let candidates = live
                    .iter()
                    .filter_map(|b| self.agent_info.get(b).cloned())
                    .collect();
                TargetResolution::Ambiguous(candidates)
            }
        }
    }

    /// Name lookup that tells an ambiguous name apart from an unknown one
    /// (identity M2) — for callers that must refuse with candidates rather
    /// than fall through to cross-instance forwarding (`GetAgentTranscript`).
    /// No former slugs (`lookup_delivery_target` adds them).
    pub fn lookup_by_name(&self, name: &str) -> LookupOutcome {
        self.lookup_resolved(name, false)
    }

    pub(super) fn lookup_resolved(&self, name: &str, former: bool) -> LookupOutcome {
        match self.read_resolve(name, former) {
            Ok(Some(block)) => match self.agent_info.get(&block) {
                Some(reg) => LookupOutcome::One(reg.clone()),
                None => LookupOutcome::NotFound,
            },
            Ok(None) => LookupOutcome::NotFound,
            Err(blocks) => {
                crate::backend::agent_resolve::record_uid_fallback("lookup.ambiguous_name");
                LookupOutcome::Ambiguous(
                    blocks
                        .iter()
                        .filter_map(|b| self.agent_info.get(b).cloned())
                        .collect(),
                )
            }
        }
    }

    /// Unregister by name (identity M2, spec §4.4.4 Q7). One live block →
    /// removed. Several → nothing is removed and the candidates are
    /// returned; the caller must not report success. None → `NotFound`.
    pub fn unregister_agent(&mut self, agent_id: &str) -> UnregisterOutcome {
        let key = super::sanitize::route_name(agent_id).unwrap_or_default().to_lowercase();
        let live = self.live_blocks_for_key(&key);
        match live.len() {
            0 => UnregisterOutcome::NotFound,
            1 => {
                let block_id = live[0].clone();
                let names = self.unregister_block(&block_id);
                UnregisterOutcome::Removed { block_id, names }
            }
            _ => {
                crate::backend::agent_resolve::record_uid_fallback(
                    "unregister.ambiguous_without_block",
                );
                let candidates = live
                    .iter()
                    .filter_map(|b| self.agent_info.get(b).cloned())
                    .collect::<Vec<_>>();
                tracing::warn!(
                    name = %agent_id,
                    candidates = %describe_candidates(&candidates),
                    "reactive: refusing to unregister an ambiguous name without a block id"
                );
                UnregisterOutcome::Ambiguous(candidates)
            }
        }
    }

    /// Unregister by block ID. Returns every name the block was bound under
    /// (empty if it was not registered) so name-keyed side state can be
    /// torn down for each.
    pub fn unregister_block(&mut self, block_id: &str) -> Vec<String> {
        let Some(names) = self.block_names.get(block_id).cloned() else {
            return Vec::new();
        };
        let display = names.display.clone();
        self.remove_block_bindings(block_id);
        self.log_audit_registration("unregister", &display, block_id, None, None);
        let mut out = vec![display];
        if let Some(s) = names.stable {
            if !out.iter().any(|n| n.eq_ignore_ascii_case(&s)) {
                out.push(s);
            }
        }
        out
    }

    /// Unregisters the block only if the spawn `expected_nonce` registered it; `true` when it did. A dying spawn's cleanup runs
    /// beside the respawn that replaces it, and could remove the new registration, which nothing makes again (#2363). A
    /// registration with no nonce (0) stays for the sweep: a stale one does less harm than a live one removed.
    pub fn unregister_block_if_nonce(&mut self, block_id: &str, expected_nonce: u64) -> bool {
        let Some(info) = self.agent_info.get(block_id) else {
            return false;
        };
        let matches = expected_nonce != 0 && info.registration_nonce == expected_nonce;
        if !matches {
            tracing::info!(
                block_id = %block_id,
                expected_nonce = expected_nonce,
                "reactive: registration changed hands since this spawn registered — skipping unregister"
            );
            return false;
        }
        self.unregister_block(block_id);
        true
    }

    /// Update the last_seen timestamp for an agent.
    #[allow(dead_code)]
    pub fn update_last_seen(&mut self, agent_id: &str) {
        let now = now_unix_millis();
        for block in self.live_blocks_for_key(&agent_id.to_lowercase()) {
            if let Some(info) = self.agent_info.get_mut(&block) {
                info.last_seen = now;
            }
        }
    }

    /// Get agent registration by agent ID — a UID, or a name held by
    /// exactly one live block. A name held by several is `None`, counted
    /// (`lookup.ambiguous_name`): callers that authorize on it fail closed,
    /// and callers that display on it show nothing rather than the wrong one.
    /// Never a former slug's agent: callers authenticate and act on this.
    pub fn get_agent(&self, agent_id: &str) -> Option<&AgentRegistration> {
        match self.read_resolve(agent_id, false) {
            Ok(Some(block)) => self.agent_info.get(&block),
            Ok(None) => None,
            Err(_) => {
                crate::backend::agent_resolve::record_uid_fallback("lookup.ambiguous_name");
                None
            }
        }
    }

    /// Whether `uid` has a live registration — a lookup with no side effect
    /// (no counter, no rate-limit token, no audit entry), for the held-jekt
    /// replay's presence check.
    pub fn has_uid_registration(&self, uid: &str) -> bool {
        self.uid_to_block.contains_key(uid)
    }

    /// The block `uid` is registered on, with no side effect — for the
    /// held-jekt replay's quiet sign-in check.
    pub fn block_for_uid(&self, uid: &str) -> Option<String> {
        self.uid_to_block.get(uid).cloned()
    }

    /// Deliver a held jekt (durable jekt spec §2.3): the ordinary delivery
    /// path, audited as `held_delivered` (or `held_retry` on failure).
    pub fn inject_held(&mut self, req: InjectionRequest) -> InjectionResponse {
        self.inject_message_inner(req, Some("held_delivered"), Some("held_retry"))
    }

    /// [`Self::inject_held`] for a row that goes ahead of a message being sent now: neither limited nor counted, so that
    /// one has what it would have had. Such rows were taken in earlier, and each send brings only a few.
    pub fn inject_held_ahead(&mut self, req: InjectionRequest) -> InjectionResponse {
        let kept = std::mem::replace(&mut self.rate_limiter, RateLimiter::new(RATE_LIMIT_MAX));
        let response = self.inject_held(req);
        self.rate_limiter = kept;
        response
    }

    /// Get agent registration by block ID.
    #[allow(dead_code)]
    pub fn get_agent_by_block(&self, block_id: &str) -> Option<&AgentRegistration> {
        self.agent_info.get(block_id)
    }

    /// Every name `block_id` is bound under (display first, then stable).
    /// Production teardown gets the same list back from [`unregister_block`];
    /// this read-only form is what registration subscribes for cloud delivery.
    pub fn names_for_block(&self, block_id: &str) -> Vec<String> {
        let Some(names) = self.block_names.get(block_id) else {
            return Vec::new();
        };
        let mut out = vec![names.display.clone()];
        if let Some(s) = &names.stable {
            if !out.iter().any(|n| n.eq_ignore_ascii_case(s)) {
                out.push(s.clone());
            }
        }
        out
    }

    /// List all registered agents.
    pub fn list_agents(&self) -> Vec<AgentRegistration> {
        self.agent_info.values().cloned().collect()
    }

    /// Inject a message into an agent's terminal.
    ///
    /// Sends `message\r` as a single payload (required for text display),
    /// then spawns 3 delayed `\r` sends at 200ms intervals as separate
    /// PTY writes to ensure submission. See `docs/specs/jekt-inject-timing.md`.
    pub fn inject_message(&mut self, req: InjectionRequest) -> InjectionResponse {
        self.inject_message_inner(req, None, None)
    }

    /// Shared delivery path behind `inject_message` (ordinary jekt, no
    /// outcome) and `inject_held` (`held_delivered` / `held_retry`). Two
    /// separate outcome params (rather than one applied uniformly) so a
    /// failed delivery is audited distinctly from a successful one.
    fn inject_message_inner(
        &mut self,
        mut req: InjectionRequest,
        outcome_on_success: Option<&str>,
        outcome_on_failure: Option<&str>,
    ) -> InjectionResponse {
        let uid = std::mem::take(&mut req.audit_source_uid);
        let outer = std::mem::replace(&mut self.delivery_source_uid, uid);
        let outer_wan = std::mem::replace(&mut self.delivery_wan, super::types::WanAudit::from_request(&req));
        let outer_lan = std::mem::replace(&mut self.delivery_lan_claimed_uid, std::mem::take(&mut req.lan_claimed_uid));
        let outer_how = std::mem::replace(&mut self.delivery_how, Some(super::sanitize::delivery_how(&req)));
        let resp = self.deliver_audited(req, outcome_on_success, outcome_on_failure);
        // Restore, not clear: leave the fields as the caller had them.
        self.delivery_source_uid = outer;
        self.delivery_wan = outer_wan;
        self.delivery_lan_claimed_uid = outer_lan;
        self.delivery_how = outer_how;
        resp
    }

    /// The body of [`Self::inject_message_inner`], with the sender's UID in
    /// `delivery_source_uid` for every audit entry it writes.
    fn deliver_audited(
        &mut self,
        mut req: InjectionRequest,
        outcome_on_success: Option<&str>,
        outcome_on_failure: Option<&str>,
    ) -> InjectionResponse {
        let now = now_unix_millis();

        let request_id = self.prepare_request(&mut req);

        // Too many at once, or something no agent is ever given.
        if let Some(why) = deliver_steps::refused_outright(&mut self.rate_limiter, &req.message) {
            return deliver_steps::early_refusal(request_id, None, why, now);
        }

        // Validate agent ID; a display name as the target means its route name.
        req.target_agent = super::sanitize::route_name(&req.target_agent).unwrap_or_default();
        if !validate_agent_id(&req.target_agent) {
            let err = format!("invalid agent ID: {}", req.target_agent);
            return deliver_steps::early_refusal(request_id, None, err, now);
        }

        // Sanitize message
        let sanitized = sanitize_message(&req.message);

        let (block_id, resolved_uid) =
            match self.resolve_delivery_target(&req, &sanitized, &request_id, now, outcome_on_failure) {
                Ok(target) => target,
                Err(refusal) => return refusal,
            };
        if let Err(refusal) =
            self.confirm_uid_identity(&req, &sanitized, &request_id, now, &block_id, resolved_uid.as_deref())
        {
            return refusal;
        }
        if let Err(refusal) =
            self.confirm_name_identity(&req, &sanitized, &request_id, now, &block_id, resolved_uid.is_some())
        {
            return refusal;
        }

        if let Some(duplicate) = super::cross_tier_dup::duplicate_response(&req, &sanitized, &request_id, &block_id, now) {
            return duplicate;
        }

        let deliver_steps::TierDecision { effective_tier, requires_stop } = deliver_steps::decide_tier(&req, &sanitized);
        let delivery_tier = req.delivery_tier.as_deref().unwrap_or("host");

        // Wrap in JEKT marker block (structured tag + human-readable header).
        // Note: `req.sig_verified` (three-state) is passed through as-is for
        // the marker's TRUST label — `is_unverified_sender` above only
        // captures the `Some(false)` case (the one that forces SENSITIVE);
        // the marker itself also needs to distinguish `None` ("never
        // checked," e.g. a Slack-bridge message) from `Some(true)`
        // ("actually verified") rather than collapsing both to the same
        // label — see `wrap_jekt_message`'s doc comment.
        let body = super::sanitize::with_body_notes(&sanitized, delivery_tier, &req);
        let sender = crate::backend::turn_gate_send::Sender::of(self, &self.delivery_source_uid); // a sender that needs the person says so in its marker
        let wrapped = sender.wrap(Marker::from_request(&req, &body, effective_tier, requires_stop, &request_id).wrap());

        // Legacy source-prefix format preserved for PTY controllers that don't
        // parse the JEKT block — the wrap_jekt_message output already includes
        // the source in the human-readable header so format_injected_message
        // is called with include_source=false here.
        let final_msg = format_injected_message(&wrapped, req.source_agent.as_deref(), false);

        let delivery = deliver_steps::Delivery {
            req: &req,
            sanitized: &sanitized,
            request_id,
            now,
            block_id,
            effective_tier,
            requires_stop,
            delivery_tier,
            outcome_on_success,
            outcome_on_failure,
        };
        let expected = if requires_stop { crate::backend::leader_waiting::expect(&delivery.block_id, &delivery.request_id) } else { None }; // announced before the message is visible
        let response = self.deliver_structured(&delivery, &final_msg).unwrap_or_else(|| self.deliver_to_pty(&delivery, &final_msg));
        if response.success && requires_stop { // the mark is set by the decision that rendered the marker, so the two cannot differ (`turn_gate`)
            let trust = Marker::from_request(&req, &body, effective_tier, requires_stop, &delivery.request_id).trust();
            crate::backend::turn_gate::mark(&delivery.block_id, req.source_agent.as_deref().unwrap_or("unknown"), trust.label(), &delivery.request_id, now);
            crate::backend::leader_waiting::arrived_for(&req, &sanitized, &delivery.block_id, trust.label(), &delivery.request_id, expected);
        }
        if response.success {
            sender.delivered(&req, &delivery.block_id, &delivery.request_id, now);
            crate::backend::jekt_delivered::note_delivery(&req, &delivery.block_id, &delivery.request_id, Marker::from_request(&req, &body, effective_tier, requires_stop, &delivery.request_id).trust().label(), agentmux_common::time::now_secs());
        }
        if response.success && !super::cross_tier_dup::carries_files(&req) {
            super::cross_tier_dup::note_delivered(&delivery.block_id, req.source_agent.as_deref().unwrap_or(""), delivery_tier, &sanitized, now);
        }
        // The quiet watch's record of an urgent message that names a task, made once the delivery is decided (backend::urgent_asks).
        crate::backend::urgent_asks::note_delivery(&req, &response);
        response
    }

    /// `text` to `block_id` the way a jekt goes: structured when the
    /// controller takes it, else typed and submitted. `false` when the controller holds it for later.
    pub(super) fn send_to_block(&self, block_id: &str, text: &str) -> Result<bool, String> {
        if let Some(deliver) = &self.message_sender {
            match deliver(block_id, text, &[], &crate::backend::message_origin::MessageOrigin::system(), None)? {
                SenderDelivery::Delivered => return Ok(true),
                SenderDelivery::Deferred => return Ok(false),
                SenderDelivery::Pty => {}
            }
        }
        let sender = self.input_sender.clone().ok_or_else(|| "input sender not configured".to_string())?;
        let _ = sender(block_id, b"\r");
        sender(block_id, format!("{text}\r").as_bytes())?;
        if tokio::runtime::Handle::try_current().is_ok() {
            let block_id = block_id.to_string();
            tokio::spawn(async move {
                for _ in 0..3 {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    let _ = sender(&block_id, b"\r");
                }
            });
        }
        Ok(true)
    }

    /// Get audit log entries, most recent first.
    pub fn get_audit_log(&self, limit: usize) -> Vec<AuditLogEntry> {
        let start = if self.audit_log.len() > limit {
            self.audit_log.len() - limit
        } else {
            0
        };
        let mut entries: Vec<_> = self.audit_log[start..].to_vec();
        entries.reverse();
        entries
    }

    /// Add an entry to the audit ring buffer. `outcome` labels a delivery
    /// that isn't an ordinary jekt (`held_delivered`, `identity-mismatch`,
    /// `system_note`, …); `reason` is a caller's free-text note
    /// (`log_fleet_action_audit`). Both are `None` for an ordinary jekt.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn log_audit(
        &mut self,
        source_agent: Option<&str>,
        target_agent: &str,
        block_id: &str,
        message: &str,
        success: bool,
        error_message: Option<&str>,
        request_id: &str,
        outcome: Option<&str>,
        reason: Option<&str>,
    ) {
        self.log_audit_full(
            source_agent, target_agent, block_id, message, success, error_message, request_id, outcome, reason, None, None,
            None, None,
        );
    }

    /// Record a registration/eviction event in the audit log — the
    /// counterpart to [`log_audit`] (which only ever recorded delivery
    /// attempts). `evicted_block`/`evicted_agent` capture whichever prior
    /// mapping a "register" call displaced, so a same-host identity
    /// collision (two panes racing to register the same agent_id) is
    /// reconstructable after the fact instead of leaving no trace.
    pub(super) fn log_audit_registration(
        &mut self,
        event_kind: &str,
        agent_id: &str,
        block_id: &str,
        evicted_block: Option<&str>,
        evicted_agent: Option<&str>,
    ) {
        let entry = AuditLogEntry {
            timestamp: now_unix_millis(),
            target_agent: agent_id.to_string(),
            block_id: block_id.to_string(),
            event_kind: event_kind.to_string(),
            evicted_block: evicted_block.map(|s| s.to_string()),
            evicted_agent: evicted_agent.map(|s| s.to_string()),
            ..Default::default()
        };

        super::audit_store::push(&mut self.audit_log, AUDIT_LOG_MAX, entry);
    }
}

impl Default for Handler {
    fn default() -> Self {
        Self::new()
    }
}

// ---- Thread-safe wrapper ----

/// Thread-safe wrapper around Handler.
pub struct ReactiveHandler {
    /// Recovers from a poisoning panic instead of passing it on: `handler_lock.rs`.
    pub(super) inner: super::handler_lock::HandlerLock,
    /// Called with the target block_id after a successful delivery whose
    /// marker says `ESCALATE=required` — the notification Router turns it
    /// into a "needs your review" OS notification (fixed text, no content).
    /// A list, not a slot: this handler is process-global, and each Router
    /// (one per broker/AppState) registers its own hook and ignores blocks
    /// that aren't in its own store — so a second AppState can never steal
    /// another's notifications (ReAgent P1 on #3654).
    needs_review_hooks: std::sync::RwLock<Vec<NeedsReviewHook>>,
}

/// See `ReactiveHandler::add_needs_review_hook`.
pub type NeedsReviewHook = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

impl ReactiveHandler {
    pub fn new() -> Self {
        Self {
            inner: super::handler_lock::HandlerLock::new(Handler::new()),
            needs_review_hooks: std::sync::RwLock::new(Vec::new()),
        }
    }

    /// Register a needs-review hook. Must not block or call back into this
    /// handler; hooks run after the inner lock is released.
    pub fn add_needs_review_hook(&self, f: NeedsReviewHook) {
        self.needs_review_hooks.write().unwrap_or_else(|e| e.into_inner()).push(f);
    }

    fn after_delivery(&self, resp: &InjectionResponse) {
        if !(resp.success && resp.requires_stop == Some(true)) {
            return;
        }
        let Some(block_id) = resp.block_id.as_deref() else { return };
        let hooks = self.needs_review_hooks.read().unwrap_or_else(|e| e.into_inner()).clone();
        for h in hooks {
            h(block_id);
        }
    }

    pub fn set_input_sender(&self, sender: InputSender) {
        self.inner.lock().set_input_sender(sender);
    }

    pub fn set_message_sender(&self, sender: MessageSender) {
        self.inner.lock().set_message_sender(sender);
    }

    /// Who keeps the disk copy of a queued message.
    pub fn set_copy_keeper(&self, keeper: super::queued_copy::CopyKeeper) {
        self.inner.lock().copy_keeper = Some(keeper);
    }

    pub fn set_agent_identity_confirmer(&self, confirmer: AgentIdentityConfirmer) {
        self.inner
            .lock()
            .set_agent_identity_confirmer(confirmer);
    }

    /// See the inner [`Handler::set_stable_agent_identity_confirmer`].
    pub fn set_stable_agent_identity_confirmer(&self, confirmer: AgentIdentityConfirmer) {
        self.inner
            .lock()
            .set_stable_agent_identity_confirmer(confirmer);
    }

    /// See the inner [`Handler::set_uid_identity_confirmer`] (identity M2).
    pub fn set_uid_identity_confirmer(&self, confirmer: AgentIdentityConfirmer) {
        self.inner
            .lock()
            .set_uid_identity_confirmer(confirmer);
    }

    /// See the inner [`Handler::set_block_liveness`] (identity M2).
    pub fn set_block_liveness(&self, probe: BlockLivenessProbe) {
        self.inner.lock().set_block_liveness(probe);
    }

    /// The reserved names stored agents keep, by UID, as found when srv starts.
    pub fn set_reserved_kept(&self, kept: HashMap<String, Vec<String>>) {
        self.inner.lock().reserved_kept = kept;
    }

    /// See the inner [`Handler::register_agent_full`] (identity M2).
    #[allow(clippy::too_many_arguments)]
    pub fn register_agent_full(
        &self,
        display: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        stable: Option<&str>,
        uid: Option<&str>,
        no_uid_counter: &'static str,
    ) -> Result<(), String> {
        self.inner.lock().register_agent_full(
            display,
            block_id,
            tab_id,
            registration_nonce,
            stable,
            uid,
            no_uid_counter,
        )
    }

    /// [`try_register_agent_with_nonce`]'s full-identity form — same
    /// non-blocking, bounded-retry lock discipline, for the spawn path.
    #[allow(clippy::too_many_arguments)]
    pub fn try_register_agent_full(
        &self,
        display: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        stable: Option<&str>,
        uid: Option<&str>,
        no_uid_counter: &'static str,
    ) -> Result<(), String> {
        let mut guard = self.try_lock_bounded()?;
        guard.register_agent_full(
            display,
            block_id,
            tab_id,
            registration_nonce,
            stable,
            uid,
            no_uid_counter,
        )
    }

    /// Every name `block_id` is bound under — see [`Handler::names_for_block`].
    pub fn names_for_block(&self, block_id: &str) -> Vec<String> {
        self.inner.lock().names_for_block(block_id)
    }

    /// The lock, or an error after a few short tries. A spawn can run on the thread that already holds it (a delivery that starts
    /// its agent): waiting there would lock the handler for ever
    /// (docs/incident/INCIDENT_2026_09_07_BACKEND_UPTIME_TIMER_FROZEN.md), and that agent is registered already.
    ///
    /// The tries are for another thread, which holds the lock for microseconds. Not trying again there could leave a live agent
    /// registered nowhere, as not every caller of `spawn_process` repairs it (#3084).
    fn try_lock_bounded(&self) -> Result<std::sync::MutexGuard<'_, Handler>, String> {
        const MAX_ATTEMPTS: u32 = 5;
        const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(2);
        for attempt in 1..=MAX_ATTEMPTS {
            match self.inner.try_lock() {
                Some(guard) => return Ok(guard),
                None => {
                    if attempt == MAX_ATTEMPTS {
                        return Err(
                            "reactive handler lock busy after retrying — skipping \
                             registration (either a same-thread reentrant call, \
                             redundant by construction on that path, or contention \
                             that outlasted the retry budget; see \
                             INCIDENT_2026_09_07_BACKEND_UPTIME_TIMER_FROZEN.md)"
                                .to_string(),
                        );
                    }
                    std::thread::sleep(RETRY_DELAY);
                }
            }
        }
        unreachable!("loop always returns on its final attempt");
    }

    #[allow(dead_code)]
    pub fn set_include_source(&self, include: bool) {
        self.inner.lock().set_include_source(include);
    }

    /// Test-facing name-only form — see [`Handler::register_agent`].
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn register_agent(
        &self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
    ) -> Result<(), String> {
        self.inner
            .lock()
            .register_agent(agent_id, block_id, tab_id)
    }

    /// See the inner [`Handler::register_agent_with_nonce`].
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn register_agent_with_nonce(
        &self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        alias: Option<&str>,
    ) -> Result<(), String> {
        self.inner
            .lock()
            .register_agent_with_nonce(agent_id, block_id, tab_id, registration_nonce, alias)
    }

    /// [`register_agent_with_nonce`] through `try_lock_bounded`. Only for tests; a spawn uses
    /// [`Self::try_register_agent_full`]. After an `Err` the registration there is another spawn's, with that one's nonce.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn try_register_agent_with_nonce(
        &self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        alias: Option<&str>,
    ) -> Result<(), String> {
        let mut guard = self.try_lock_bounded()?;
        guard.register_agent_with_nonce(agent_id, block_id, tab_id, registration_nonce, alias)
    }

    /// See the inner [`Handler::unregister_agent`] — by name, refusing an
    /// ambiguous one (identity M2).
    pub fn unregister_agent(&self, agent_id: &str) -> UnregisterOutcome {
        self.inner.lock().unregister_agent(agent_id)
    }

    /// The live blocks `unregister_agent` would remove for `name`.
    pub fn blocks_named(&self, name: &str) -> Vec<String> {
        let key = super::sanitize::route_name(name).unwrap_or_default().to_lowercase();
        self.inner.lock().live_blocks_for_key(&key)
    }

    /// See the inner [`Handler::unregister_block`]. Returns the names the
    /// block was bound under.
    pub fn unregister_block(&self, block_id: &str) -> Vec<String> {
        self.inner.lock().unregister_block(block_id)
    }

    /// See the inner [`Handler::unregister_block_if_nonce`] — atomic
    /// compare-and-remove under the handler lock (issue #2363).
    pub fn unregister_block_if_nonce(&self, block_id: &str, expected_nonce: u64) -> bool {
        self.inner
            .lock()
            .unregister_block_if_nonce(block_id, expected_nonce)
    }

    #[allow(dead_code)]
    pub fn update_last_seen(&self, agent_id: &str) {
        self.inner.lock().update_last_seen(agent_id);
    }

    pub fn get_agent(&self, agent_id: &str) -> Option<AgentRegistration> {
        self.inner.lock().get_agent(agent_id).cloned()
    }

    /// See the inner [`Handler::has_live_name`].
    pub fn has_live_name(&self, name: &str) -> bool {
        self.inner.lock().has_live_name(name)
    }

    /// See the inner [`Handler::lookup_by_name`] (identity M2).
    pub fn lookup_by_name(&self, name: &str) -> LookupOutcome {
        self.inner.lock().lookup_by_name(name)
    }

    /// Used by `server/app_api/fleet.rs`'s ordinary (non-reentrant) request
    /// handlers — no longer dead code, but NOT safe to call from
    /// `spawn_process`'s skip-arm; see [`try_get_agent_by_block`] for why.
    pub fn get_agent_by_block(&self, block_id: &str) -> Option<AgentRegistration> {
        self.inner
            .lock()
            .get_agent_by_block(block_id)
            .cloned()
    }

    /// [`get_agent_by_block`] for a caller whose thread may hold the lock already (`spawn_process`, after a registration it had to
    /// skip): waiting would lock the handler for ever, as at `try_lock_bounded`. `None` also when the lock stayed busy.
    pub fn try_get_agent_by_block(&self, block_id: &str) -> Option<AgentRegistration> {
        const MAX_ATTEMPTS: u32 = 5;
        const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(2);
        for attempt in 1..=MAX_ATTEMPTS {
            match self.inner.try_lock() {
                Some(guard) => return guard.get_agent_by_block(block_id).cloned(),
                None => {
                    if attempt == MAX_ATTEMPTS {
                        return None;
                    }
                    std::thread::sleep(RETRY_DELAY);
                }
            }
        }
        unreachable!("loop always returns on its final attempt");
    }

    pub fn list_agents(&self) -> Vec<AgentRegistration> {
        self.inner.lock().list_agents()
    }

    pub fn inject_message(&self, req: InjectionRequest) -> InjectionResponse {
        let resp = self.inner.lock().inject_message(req);
        self.after_delivery(&resp);
        resp
    }

    /// See [`Handler::deliver_system_note`].
    pub fn deliver_system_note(&self, target_agent: &str, text: &str) -> Result<(), String> {
        self.inner.lock().deliver_system_note(target_agent, &super::sanitize::with_system_note_marker(text))
    }

    /// See [`Handler::inject_held`].
    pub fn inject_held(&self, req: InjectionRequest) -> InjectionResponse {
        let resp = self.inner.lock().inject_held(req);
        self.after_delivery(&resp);
        resp
    }

    /// See [`Handler::inject_held_ahead`].
    pub fn inject_held_ahead(&self, req: InjectionRequest) -> InjectionResponse {
        let resp = self.inner.lock().inject_held_ahead(req);
        self.after_delivery(&resp);
        resp
    }

    /// See [`Handler::has_uid_registration`].
    pub fn has_uid_registration(&self, uid: &str) -> bool {
        self.inner.lock().has_uid_registration(uid)
    }

    /// See [`Handler::block_for_uid`].
    pub fn block_for_uid(&self, uid: &str) -> Option<String> {
        self.inner.lock().block_for_uid(uid)
    }

    pub fn get_audit_log(&self, limit: usize) -> Vec<AuditLogEntry> {
        self.inner.lock().get_audit_log(limit)
    }

    /// Records an action that is no message (a stop, a pane closed, a credential given, a seat, a rename) in the same audit ring: who
    /// did it, what (`"pane.close"`), to what and how it went (`action_audit.rs`). `target_agent` is the block's agent, or the block's
    /// id when it has none. `reason` is the caller's own note, where it has one.
    #[allow(clippy::too_many_arguments)]
    pub fn log_fleet_action_audit(
        &self,
        source_agent: Option<&str>,
        target_agent: &str,
        block_id: &str,
        action: &str,
        success: bool,
        error_message: Option<&str>,
        request_id: &str,
        reason: Option<&str>,
    ) {
        self.audit_fleet_action(source_agent, target_agent, block_id, action, success, error_message, request_id, reason);
    }
}

impl Default for ReactiveHandler {
    fn default() -> Self {
        Self::new()
    }
}

/// Global reactive handler singleton.
static GLOBAL_HANDLER: OnceLock<ReactiveHandler> = OnceLock::new();

/// Get or initialize the global reactive handler.
pub fn get_global_handler() -> &'static ReactiveHandler {
    GLOBAL_HANDLER.get_or_init(ReactiveHandler::new)
}

#[cfg(test)]
#[path = "handler_needs_review_tests.rs"] mod needs_review_hook_tests;
#[path = "handler_if_absent.rs"] pub mod if_absent;
