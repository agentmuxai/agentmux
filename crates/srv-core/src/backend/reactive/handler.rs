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
    block_to_uid: HashMap<String, String>,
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
    /// The route form of the display name the block's own agent record has NOW (looked up by the UID the pane
    /// carries), a third source for the same check. The controller's live id is captured from the spawn env, which
    /// carries the stable slug, and is refreshed only by a registration or a turn: a renamed agent whose pane was
    /// respawned and is idle (so no turn has refreshed it) answers its old slug there, and a message to its
    /// current name was refused as an identity mismatch, which never starts the turn that would have refreshed it.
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

    /// [`register_agent`], recording the registering persistent-controller
    /// spawn's process-wide registration nonce
    /// (`AgentRegistration::registration_nonce`) so its own exit-handler
    /// can later compare-and-remove ([`unregister_block_if_nonce`])
    /// instead of blindly wiping a fallback respawn's fresh registration
    /// (issue #2363).
    ///
    /// `alias`, if given, becomes the block's *stable* name binding
    /// ([`NameBindings::stable`]): kept when a later call replaces the
    /// display binding, so a jekt addressed to `AGENTMUX_AGENT_ID` still
    /// resolves after the display name has moved on post-rename.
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

    /// The full registration (identity M2, spec §4.4.2): `display` is the
    /// block's display binding, `stable` its stable binding (set or kept),
    /// `uid` its identity when the caller knows it, and `no_uid_counter` the
    /// §9.2 counter to bump when it does not.
    ///
    /// **Eviction is by identity, never by name:**
    /// - `uid` already registered on another block → that block is evicted
    ///   entirely (a respawn).
    /// - a name already held by another block is left alone **unless**
    ///   neither block has a UID — that case keeps today's name eviction
    ///   exactly, and is counted.
    /// - a block that has a UID keeps it when re-registered without one
    ///   (sticky — a transient row miss on the presence path must not drop a
    ///   live block out of `uid_to_block`); a block without one is upgraded
    ///   in place when a later registration supplies one.
    // Eight parameters because the three identity facets (display, stable,
    // uid) plus the counter site are each optional independently; bundling
    // them would move the same eight names into a struct literal at every
    // call site without making any of them clearer.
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
        let stable_final: Option<String> = stable
            .map(str::to_string)
            .or_else(|| prev.as_ref().and_then(|p| p.stable.clone()));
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

    /// Read-only name resolution shared by [`get_agent`] and
    /// [`lookup_by_name`]: `Ok(Some(block))` for a UID hit or a name held
    /// by exactly one live block, `Ok(None)` for nothing, `Err(blocks)` for
    /// a name several live blocks hold. Liveness is consulted **only when
    /// the name is contested** (spec §4.4.4 Q9): an uncontested registration
    /// is never second-guessed, so a block that is momentarily between
    /// controllers (a `resync_controller` replace, or a frontend register
    /// that beats the resync) is not answered as "not found" — which would
    /// forward a purely local miss to other instances. A former slug answers
    /// only when `former` (a delivery target, never a name that acts).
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

    /// Unregister by block ID **only if** the current registration was
    /// written by the spawn with `expected_nonce` — a
    /// compare-and-remove for persistent-controller exit-handlers (issue
    /// #2363: the handler's `is_current_generation` gate is read once,
    /// while a fallback respawn re-registers on a parallel task; an
    /// unconditional [`unregister_block`] here could wipe the NEW spawn's
    /// registration, leaving the live agent invisible to Tier-1 delivery
    /// with nothing left to re-register it). The nonce is process-wide
    /// unique, so the guard also holds across controller replacement
    /// (`resync_controller` — codex P1 on PR #2500), where a
    /// controller-local generation would restart at 1 and collide. Runs
    /// atomically under the handler's own lock (via the outer wrapper).
    /// A registration with no recorded nonce (0 — HTTP/PTY paths) is
    /// never removed by this variant: leaving a stale entry to the TTL
    /// sweep is strictly safer than deleting a live one.
    ///
    /// Returns true if the registration was ours and was removed.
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
        let body = super::sanitize::with_wan_pin_note(&sanitized, delivery_tier, &req);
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

    /// Deliver one of srv's own `[AgentMux]` system notes to `target_agent`
    /// now, which starts a turn if none is running; an informational note
    /// waits for the next one instead (`held_notes`). Not a jekt: no marker
    /// block, tier or trust label, because nothing but srv wrote the text,
    /// and no jekt or forwarded text can carry the marker
    /// (`sanitize::neutralize_markers`).
    /// Routed like a jekt: the controller's structured channel, else
    /// keystrokes. Audited as `system_note` from `agentmux`.
    pub fn deliver_system_note(&mut self, target_agent: &str, text: &str) -> Result<(), String> {
        self.system_note(target_agent, text).map(|_| ())
    }

    /// [`Self::deliver_system_note`], saying whether the note is written to the agent now (`true`) or its process holds it,
    /// in memory, for when it can take it (`false`).
    fn system_note(&mut self, target_agent: &str, text: &str) -> Result<bool, String> {
        let block_id = self.note_target(target_agent)?;
        let result = self.send_to_block(&block_id, text);
        let request_id = uuid::Uuid::new_v4().to_string();
        self.log_audit(
            Some("agentmux"),
            target_agent,
            &block_id,
            text,
            result.is_ok(),
            result.as_ref().err().map(String::as_str),
            &request_id,
            Some("system_note"),
            None,
        );
        result
    }

    /// `text` to `block_id` the way a jekt goes: structured when the
    /// controller takes it, else typed and submitted. `false` when the controller holds it for later.
    fn send_to_block(&self, block_id: &str, text: &str) -> Result<bool, String> {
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

    /// Bounded `try_lock`, shared by the spawn-path entry points — see
    /// [`try_register_agent_with_nonce`]'s doc comment for the reasoning.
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

    /// Like [`register_agent_with_nonce`], but never blocks indefinitely: if
    /// the lock is still held after a short bounded retry
    /// (`try_lock_bounded`), this returns an error instead of
    /// waiting for it. Test-only; the spawn path uses the full-identity
    /// form, [`Self::try_register_agent_full`], which shares this
    /// reasoning.
    ///
    /// The case that matters is this exact call running on the same OS
    /// thread as an in-flight `inject_message` — the reactive-delivery spawn
    /// fallback (`bootstrap/delivery.rs`'s `install_agent_turn_delivery`) runs a
    /// respawn synchronously on the injecting thread via `block_in_place`,
    /// and that respawn's own auto-registration
    /// (`PersistentSubprocessController::spawn_process`) used to re-lock this
    /// same non-reentrant `Mutex<Handler>` two modules away from the
    /// call site `TurnRegistration::Skip` actually guards — permanently
    /// deadlocking the reactive handler process-wide (every persistent
    /// agent's first message after an idle period, or after any srv
    /// restart). See `docs/incident/INCIDENT_2026_09_07_BACKEND_UPTIME_TIMER_FROZEN.md`.
    ///
    /// Skipping in that case loses nothing: `inject_message` only reaches
    /// the spawn fallback after resolving `target_agent` through
    /// `resolve_target` (the `uid_to_block` / `name_to_blocks` registry),
    /// so this exact agent/block pair is registered BY
    /// CONSTRUCTION before this call is ever reached on that path — the
    /// same "redundant, not just deadlock-prone" reasoning documented on
    /// `TurnRegistration::Skip` for the sibling re-lock it guards.
    ///
    /// Genuine cross-thread contention is a real, separate risk this
    /// method does not get to treat as harmless: `respawn_once_for_
    /// leftover_queue` and other internal callers reach `spawn_process`
    /// directly, with no `run_agent_turn` `Register`-tail behind them to
    /// repair a skip — a losing race there can leave a live respawned
    /// agent unregistered and unreachable until a human intervenes via
    /// the UI (#3084). The retry loop in `try_lock_bounded`
    /// exists for exactly that case: a same-thread reentrant call can
    /// never succeed no matter how many times it retries (nothing on
    /// that call stack can release the lock), but ordinary cross-thread
    /// contention — a few HashMap reads under the same lock elsewhere,
    /// typically microseconds — very likely clears within the retry
    /// budget. See the comment in this method's body for the full reasoning.
    ///
    /// A skip's caller (`spawn_process`) is also responsible for not
    /// trusting `registration_nonce` as this spawn's exit-time cleanup
    /// key when the call returns `Err` here — the registration this
    /// skip left in place (if any) still belongs to whichever nonce is
    /// actually on record, not to this spawn's own unwritten one. See
    /// `spawn_process`'s handling of `try_register_agent_full`'s `Err` arm.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    pub fn try_register_agent_with_nonce(
        &self,
        agent_id: &str,
        block_id: &str,
        tab_id: Option<&str>,
        registration_nonce: u64,
        alias: Option<&str>,
    ) -> Result<(), String> {
        // Bounded retry, not a single attempt (#3084): the spawn-path
        // registration (`PersistentSubprocessController::spawn_process`'s
        // auto-registration, via `try_register_agent_full`, which shares
        // `try_lock_bounded`) is shared by every caller that spawns a
        // process — including `respawn_once_for_leftover_queue`, which
        // calls `spawn_process` directly with no `run_agent_turn`
        // `Register`-tail to repair a skip. A single `try_lock` cannot
        // tell "the SAME thread already holds this lock" (the reentrant
        // deadlock this method exists to avoid — retrying never helps,
        // nothing on this call stack can release it) apart from "a
        // DIFFERENT thread holds it briefly for an unrelated op" (e.g.
        // `list_agents()` — a few HashMap reads, typically microseconds).
        // Retrying costs the reentrant case a few bounded, wasted
        // milliseconds and still correctly returns `Err`; it costs the
        // ordinary-contention case nothing in the near-universal case
        // where the next attempt lands after the brief holder is done —
        // "bounded stalling beats silent loss", the same tradeoff
        // `bootstrap/delivery.rs`'s `block_in_place` fallback already makes.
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

    /// Non-blocking counterpart to [`get_agent_by_block`], for the one
    /// caller that can be running on a thread already holding this lock:
    /// `spawn_process`'s handling of a skipped registration
    /// (`try_register_agent_with_nonce` returning `Err`).
    ///
    /// reagent P0 on PR #3084 (caught twice — the fix for the P1 nonce-leak
    /// finding introduced this exact regression on its first attempt): that
    /// fix originally called the plain, blocking [`get_agent_by_block`]
    /// from inside the skip arm. In the routine reentrant case — the same
    /// thread already holds `self.inner` via an in-flight `inject_message`
    /// — that blocking `.lock()` reproduces INCIDENT_2026_09_07's exact
    /// permanent self-deadlock, on the very thread `try_register_agent_
    /// with_nonce`'s own retry-then-fail was designed to protect. Same
    /// bounded-retry reasoning as that method: a same-thread reentrant call
    /// can never succeed (nothing on this call stack releases the lock) and
    /// correctly returns `None` after exhausting the budget — the caller's
    /// nonce-leak mitigation simply doesn't apply in that sub-case, which is
    /// a strict improvement on the pre-this-PR baseline (no cleanup, but no
    /// deadlock either), not a regression. Ordinary cross-thread contention
    /// gets a real chance to succeed, same as the sibling method.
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

    /// [`Self::deliver_system_note`], saying whether it was written to the agent (`true`) or only queued for it (`false`).
    pub fn tell_system_note(&self, target_agent: &str, text: &str) -> Result<bool, String> {
        self.inner.lock().system_note(target_agent, &super::sanitize::with_system_note_marker(text))
    }

    /// See [`Handler::inject_held`].
    pub fn inject_held(&self, req: InjectionRequest) -> InjectionResponse {
        let resp = self.inner.lock().inject_held(req);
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

    /// Records an action that isn't a jekt injection (fleet bulk-stop,
    /// pane-lifecycle close/etc., an AWS credential grant, a seat change, a rename: callers in
    /// `crates/srv/src/server/app_api/`) into the SAME audit ring buffer, as an action row
    /// (`action_audit.rs`): who did it, what (`action`, e.g. `"fleet.bulk-stop"`, `"pane.close"`),
    /// to what and how it went, with no byte count (`SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md`
    /// §6); `target_agent` is the
    /// resolved agent name for `block_id` when known, else `block_id` itself
    /// (an unregistered/already-stopped block has no agent to name).
    ///
    /// `reason`: an optional caller-supplied free-text note (e.g.
    /// `ClosePane`'s `reason` field, SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md
    /// §5.2). `None` for every pre-existing caller (`FleetBulkStop` has no
    /// such field today) — purely additive, no behavior change for them.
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
