// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps of `inject_identity_env_with_broker`, one function each, in the order the gate runs
//! them. They stay in the `inject` module tree (a child of `inject.rs`, where the gate and its tests
//! live) so the gate is read and changed as one unit; the INV-A warning on
//! `inject_identity_env_with_broker` covers every step here, `gate_oauth_failure` included.

use super::*;

use std::collections::HashSet;

use crate::backend::storage::store::AgentInstance;

/// A block with no active agent instance: nothing to inject, unless it names a deleted agent.
pub(super) fn check_row_less_block(mstore: &Store, block_id: &str) -> Result<(), SpawnGateError> {
    // #3577: a block that names an agent which was DELETED — its pane
    // survived the delete (another window, or mid-spawn) — is refused,
    // not spawned on the shared login with no identity. Only a
    // positive "deleted" signal refuses; every other row-less block
    // keeps today's behaviour.
    if let Some(agent_id) = block_agent_id(mstore, block_id) {
        if mstore.agent_was_deleted(&agent_id) {
            return Err(SpawnGateError::AgentDeleted { agent_id });
        }
    }
    // Otherwise the block has no agent instance row — nothing to
    // inject, and no gating either: template sessions and quick-launch
    // panes are outside the managed-credentials contract.
    Ok(())
}

/// An empty or "blank" identity_id is expected on a modern launch, not a bypass: note it at debug
/// with what actually resolves the credentials.
///
/// `identity_id` is a legacy column. A launch records a single account there only when it has
/// one (reattach/fork/create); a plain launch has no single account pick, and credentials never
/// resolve through this column — the layer-3 gate resolves the agent's per-provider account
/// bindings (or, on a model route, the route) whether it is empty or not (#2463's bypass is
/// closed by the binding/provider gate, steps 4-5, not by this line). A genuinely missing
/// account is told by `gate_oauth_failure`'s own `identity.spawn.blocked` warning; this note
/// explains the empty column without claiming a failure.
///
/// `resolve_bindings_for_instance` (step 3) keys strictly off `instance.definition_id`, so the
/// outcome is the same whatever `identity_id` contains.
pub(super) fn note_blank_identity(
    instance: &AgentInstance,
    block_id: &str,
    bindings: &[IdentityBinding],
    on_route: bool,
) {
    if !(instance.identity_id.is_empty() || instance.identity_id == "blank") {
        return;
    }
    if on_route {
        tracing::debug!(
            target: "identity",
            "instance {} has no launch account recorded (identity_id empty); it runs on a model \
             route, so credentials come from the route",
            block_id
        );
    } else if bindings.is_empty() {
        tracing::debug!(
            target: "identity",
            "instance {} has no launch account recorded (identity_id empty) and no direct account \
             links; the layer-3 gate decides",
            block_id
        );
    } else {
        tracing::debug!(
            target: "identity",
            "instance {} has no launch account recorded (identity_id empty); {} account binding(s) \
             resolve credentials",
            block_id,
            bindings.len()
        );
    }
}

/// The agent definition's own CLI provider (canonical), and the launch's template parent.
pub(super) fn definition_provider(mstore: &Store, id_store: &Store, instance: &AgentInstance) -> (Option<String>, String) {
    // Layer-3 gate input: the agent definition's own CLI provider (the
    // oauth-class provider every launch of this agent uses, whether or not
    // a binding row exists for it). A missing definition row reads as no
    // expected provider — the per-binding gate still applies to whatever
    // links exist.
    //
    // Provider is resolved via `id_store.resolve_effective_provider_id`
    // (`backend/storage/agents/definition.rs`), the one resolver `agent_open.rs`'s
    // spawn path also uses, so this gate checks credentials for exactly the
    // provider that will run: the agent's own, read-only after creation, or
    // its bundle's when it has none (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md
    // §3.1). One resolver for both call sites so they can't disagree (#2587).
    //
    // Canonicalized via `resolve_provider_alias` (codex P1 on PR #2377): a
    // definition's own `provider` field predates this alias table in rare
    // cases, and this value is compared in steps 4 and 5 against `injected_oauth` /
    // `bindings`' raw (possibly aliased) provider strings — comparing
    // uncanonicalized would let a genuinely-injected alias-only binding
    // still trip the "no account bound" gate. Applied to the bundle-
    // resolved value, not the raw column, so an aliased definition whose
    // bundle already carries the canonical id doesn't get re-aliased
    // incorrectly (resolve_provider_alias is idempotent on an
    // already-canonical id, so this is safe either way).
    match mstore.agent_def_get(&instance.definition_id) {
        Ok(Some(d)) => {
            let effective_provider = id_store.resolve_effective_provider_id(&d);
            let template_parent_id = template_parent_id_if_seeded(mstore, &d.parent_id);
            (
                Some(resolve_provider_alias(&effective_provider).to_string()),
                template_parent_id,
            )
        }
        Ok(None) => (None, String::new()),
        Err(e) => {
            tracing::warn!(
                target: "identity",
                "definition lookup failed for {}: {}",
                instance.definition_id,
                e,
            );
            (None, String::new())
        }
    }
}

// Gate helper for an unresolvable oauth-class binding/provider. Always
// blocks the spawn — an oauth-class provider must resolve to a real
// bound IdentityAccount, full stop.
//
// `use_ambient_login` used to let this fall through to the user's
// global/ambient CLI login instead of blocking. That escape hatch is
// retired (PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md §7,
// "single point, not global"): a credential the app can't attribute to
// a specific account is exactly the state that left Marks
// silently working with an untracked, unrefreshed shared-dir credential
// and no visible account anywhere in Connectors. The flag is no longer read.
pub(super) fn gate_oauth_failure(instance: &AgentInstance, provider: &str, linked: bool, detail: &str) -> Result<(), SpawnGateError> {
    tracing::warn!(
        target: "identity",
        "identity.spawn.blocked: no credentials for provider {} \
         (definition {}, identity {}) — {}; spawn refused \
         (single-point enforcement)",
        provider,
        instance.definition_id,
        instance.identity_id,
        detail,
    );
    Err(SpawnGateError::MissingCredentials {
        provider: provider.to_string(), linked,
    })
}

/// The per-binding step (4): injects each binding's account into the spawn env, and remembers which
/// oauth providers it injected for the unbound-provider gate that follows.
pub(super) struct BindingInjector<'a> {
    pub(super) id_store: &'a Arc<Store>,
    pub(super) identity_store: &'a Arc<Store>,
    pub(super) broker: Option<&'a Arc<Broker>>,
    pub(super) instance: &'a AgentInstance,
    /// Canonical ids of the oauth providers a binding injected.
    pub(super) injected_oauth: HashSet<String>,
    pub(super) mstore: &'a Store,
    /// The agent definition's own provider, and whether it runs on a model server of its own.
    pub(super) def_provider: Option<&'a str>,
    pub(super) own_endpoint: bool,
}

impl BindingInjector<'_> {
    // Step 4: per-binding resolution + env injection.
    //
    // Each binding's provider determines HOW its account contributes
    // to the agent's env (SPEC_OAUTH_IDENTITY_BUNDLES §4.3):
    //   - ApiKey  — resolve secret_ref to a string, inject as env var(s).
    //   - OAuth   — expect SecretRef::OAuthConfigDir, inject its dir
    //               as the provider's config-dir env var.
    //
    // Api-key-class per-binding failures (unknown provider, account row
    // missing, mismatched secret_ref, secret resolution failed) are logged
    // and skipped — other bindings still inject. Oauth-class failures go
    // through the layer-3 gate, which always blocks.
    pub(super) fn inject(&mut self, binding: &IdentityBinding, env_vars: &mut HashMap<String, String>) -> Result<(), SpawnGateError> {
        let key_route = is_key_route_binding(binding, self.def_provider);
        // The Claude account is discarded for an agent on its own endpoint: not injected, not required.
        if self.own_endpoint && (key_route || resolve_provider_alias(&binding.provider) == "claude") {
            return Ok(());
        }
        // An Anthropic API key on a Claude agent goes through the gateway: the agent never holds it.
        if key_route {
            if inject_key_route(self.mstore, self.id_store, self.identity_store, self.instance, binding, env_vars) {
                self.injected_oauth.insert("claude".to_string());
            }
            return Ok(());
        }
        let class = match provider_class(&binding.provider) {
            Some(c) => c,
            None => {
                tracing::warn!(
                    target: "identity",
                    "no provider class for {} (binding for identity {}) — skipping",
                    binding.provider,
                    self.instance.identity_id,
                );
                return Ok(());
            }
        };
        let is_oauth_class = matches!(class, ProviderClass::OAuth { .. });

        let Some((account, account_store)) = self.bound_account(binding, is_oauth_class)? else {
            return Ok(());
        };

        match class {
            ProviderClass::ApiKey { env_vars: env_keys } => {
                self.inject_api_key(binding, env_keys, &account, env_vars);
                Ok(())
            }
            ProviderClass::OAuth { config_dir_env_var } => {
                self.inject_oauth(binding, config_dir_env_var, &account, &account_store, env_vars)
            }
        }
    }

    /// The binding's account, from this channel's store only (`resolve_account_for_spawn`). `None`
    /// skips a binding that can't be read; an oauth-class one that can't is refused.
    fn bound_account(&self, binding: &IdentityBinding, is_oauth_class: bool) -> Result<Option<(IdentityAccount, Arc<Store>)>, SpawnGateError> {
        // Per-channel ONLY (see `resolve_account_for_spawn`) — a credential
        // authenticated in another channel must not satisfy this spawn.
        match resolve_account_for_spawn(self.id_store, &binding.account_id) {
            Ok(Some(pair)) => Ok(Some(pair)),
            Ok(None) => {
                // The post-delete case (analysis §2.3): the link survived
                // (or was cascaded and re-created stale) but the account
                // row is gone. For oauth-class providers this is the
                // load-bearing layer-3 gate — no more silent fallback to
                // the user's global login.
                if is_oauth_class {
                    gate_oauth_failure(
                        self.instance, &binding.provider, true,
                        &format!("account {} row not found", binding.account_id),
                    )?;
                    return Ok(None);
                }
                tracing::warn!(
                    target: "identity",
                    "account {} bound to identity {} but row not found — skipping",
                    binding.account_id,
                    self.instance.identity_id,
                );
                Ok(None)
            }
            Err(e) => {
                if is_oauth_class {
                    gate_oauth_failure(
                        self.instance, &binding.provider, true,
                        &format!("account lookup failed for {}: {}", binding.account_id, e),
                    )?;
                    return Ok(None);
                }
                tracing::warn!(
                    target: "identity",
                    "account lookup failed for {}: {}",
                    binding.account_id,
                    e,
                );
                Ok(None)
            }
        }
    }

    /// An api-key-class binding: its secret goes into every env var the provider lists.
    /// A secret that can't be resolved is logged and skipped; other bindings still inject.
    fn inject_api_key(&self, binding: &IdentityBinding, env_keys: &[&str], account: &IdentityAccount, env_vars: &mut HashMap<String, String>) {
        let secret = match resolve_account_secret(account, self.id_store, self.identity_store) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(
                    target: "identity",
                    "secret resolution failed for account {} (provider {}): {} — skipping",
                    binding.account_id,
                    binding.provider,
                    e,
                );
                // Nor a key of the same name srv inherited: the agent would run on it without a word.
                crate::backend::spawn_env::endpoint::empty_unset(env_vars, env_keys);
                let said = format!("AgentMux could not read the saved key of {}, so this agent started without it", account.name);
                super::super::signin_notice::unreadable(self.broker, &self.instance.block_id, &account.id, said);
                return;
            }
        };
        super::super::signin_notice::readable(self.broker, &self.instance.block_id, &account.id);
        // A key placed in an agent's environment is never written into a transcript.
        crate::backend::transcript::withhold::register(&secret);
        let env_key_count = env_keys.len();
        for key in env_keys {
            env_vars.insert(key.to_string(), secret.clone());
        }
        tracing::info!(
            target: "identity",
            "injected {} env var(s) for api-key provider {} (identity={}, account={})",
            env_key_count,
            binding.provider,
            self.instance.identity_id,
            binding.account_id,
        );
    }

    /// An oauth-class binding: the account's config dir goes into the provider's config-dir env var,
    /// after the isolation checks. Anything that can't be resolved is refused by the layer-3 gate.
    fn inject_oauth(
        &mut self,
        binding: &IdentityBinding,
        config_dir_env_var: &str,
        account: &IdentityAccount,
        account_store: &Arc<Store>,
        env_vars: &mut HashMap<String, String>,
    ) -> Result<(), SpawnGateError> {
        // OAuth-class bindings expect SecretRef::OAuthConfigDir.
        // Any other variant is a misconfiguration — the account is
        // unresolvable for this provider, so it goes through the
        // layer-3 gate rather than silently leaving the CLI on the
        // user's global login.
        let dir = match &account.secret_ref {
            SecretRef::OAuthConfigDir { dir } => dir.clone(),
            other => {
                gate_oauth_failure(
                    self.instance, &binding.provider, true,
                    &format!(
                        "non-OAuthConfigDir secret_ref ({:?}) on account {}",
                        other, binding.account_id,
                    ),
                )?;
                return Ok(());
            }
        };
        self.refuse_unisolated_dir(binding, &dir)?;
        env_vars.insert(config_dir_env_var.to_string(), dir.clone());
        if resolve_provider_alias(&binding.provider) == "claude" && matches!(self.def_provider, None | Some("claude")) {
            // Claude Code takes a key or token in its environment over the account's sign-in.
            let inherited = std::env::var("ANTHROPIC_BASE_URL").ok();
            crate::backend::spawn_env::endpoint::empty_inherited_logins(env_vars, inherited.as_deref());
        }
        let mut sealed_shut = false;
        if resolve_provider_alias(&binding.provider) == "codex" {
            // The sign-in is sealed at rest; unseal it for this run (and migrate a
            // plaintext file from before this change). A failure never blocks the
            // spawn: the CLI runs signed out and says so.
            if let Err(e) = crate::identity::signin_seal::materialize(self.identity_store, "codex", &account.id, std::path::Path::new(&dir)) {
                tracing::warn!(target: "identity", account = %account.id, error = %e, "sign-in: the sealed Codex sign-in could not be materialized");
                // Signed out only where a sealed sign-in has nothing in its place: not for a store that can't be
                // asked about an account that saved none, nor for a newer file that was left as it was.
                let home = std::path::Path::new(&dir);
                sealed_shut = crate::identity::signin_seal::has_sealed_marker(home) && !home.join("auth.json").exists();
                if sealed_shut {
                    let said = format!("AgentMux could not open the saved sign-in of {}, so this agent started signed out", account.name);
                    super::super::signin_notice::unreadable(self.broker, &self.instance.block_id, &account.id, said);
                }
            } else {
                super::super::signin_notice::readable(self.broker, &self.instance.block_id, &account.id);
            }
        }
        if crate::identity::resolver::provider::account_is_optional(&binding.provider) {
            // agy keeps its sign-in in the OS credential store unless told to use a file: with this the account's folder holds it.
            env_vars.insert(crate::backend::agy_signin::FILE_STORAGE_VAR.to_string(), "1".to_string());
        }
        // Canonicalized (#2377) — see `definition_provider`;
        // its provider is now canonical too, so
        // this must match it on the same terms.
        self.injected_oauth.insert(resolve_provider_alias(&binding.provider).to_string());
        tracing::info!(
            target: "identity",
            "injected {} for oauth provider {} (identity={}, account={})",
            config_dir_env_var,
            binding.provider,
            self.instance.identity_id,
            binding.account_id,
        );
        self.refresh_oauth_status(binding, account, account_store, &dir, sealed_shut);
        Ok(())
    }

    /// Refuse a config dir that is the provider's ambient home, or whose CLAUDE.md isolation can't be seeded.
    fn refuse_unisolated_dir(&self, binding: &IdentityBinding, dir: &str) -> Result<(), SpawnGateError> {
        // Block unconditionally if this account's config dir IS the
        // provider's literal ambient home (e.g. `~/.claude`) rather
        // than an AgentMux-isolated dir — nothing upstream of this
        // point validates that, and a real, currently-live account
        // configured exactly this way was found in this repo's own
        // data (docs/status/STATUS_IDENTITY_ISOLATION_GATE_NOT_ENFORCING_2026_08_20.md
        // §8). See docs/specs/SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25.md.
        if let Some(provider_cfg) =
            crate::backend::providers::get_provider(resolve_provider_alias(&binding.provider))
        {
            if crate::backend::providers::is_provider_ambient_home_dir(provider_cfg, dir) {
                tracing::warn!(
                    target: "identity",
                    "identity.spawn.blocked: account {} for provider {} \
                     resolves to the ambient home dir ({}) — refusing to \
                     spawn (identity {})",
                    binding.account_id,
                    binding.provider,
                    dir,
                    self.instance.identity_id,
                );
                return Err(SpawnGateError::AmbientHomeDirNotAllowed {
                    provider: binding.provider.clone(),
                    dir: dir.to_string(),
                });
            }
            // `dir` is confirmed NOT the ambient home at this point —
            // but a genuinely separate isolated dir can still lack a
            // CLAUDE.md of its own, which Claude Code CLI treats as
            // "fall through to the real $HOME/.claude/CLAUDE.md,"
            // not "no user-level memory file." Idempotent — cheap
            // no-op after the first call. Fail closed (same as the
            // ambient-home-dir check above) rather than warn-and-
            // continue: Codex P1 + ReAgent P1 on PR #2854 — a
            // warn-only failure here would launch the agent with
            // exactly the unprotected condition this fix exists to
            // close. See SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md.
            if let Err(e) =
                crate::backend::providers::seed_claude_md_placeholder_if_missing(provider_cfg, dir)
            {
                tracing::warn!(
                    target: "identity",
                    "identity.spawn.blocked: account {} for provider {} \
                     failed CLAUDE.md isolation seed ({}) — refusing to \
                     spawn (identity {})",
                    binding.account_id,
                    binding.provider,
                    e,
                    self.instance.identity_id,
                );
                return Err(SpawnGateError::ClaudeMdSeedFailed {
                    provider: binding.provider.clone(),
                    dir: dir.to_string(),
                    error: e.to_string(),
                });
            }
            // Soft-fail: a missing setting costs old transcripts or a
            // later compaction, not isolation, so it never blocks a spawn.
            for (what, e) in crate::backend::providers::seed_managed_claude_settings(provider_cfg, dir) {
                let (account, provider) = (&binding.account_id, &binding.provider);
                tracing::warn!(target: "identity", "account {account} for provider {provider}: could not set {what} in {dir} ({e})");
            }
        }
        Ok(())
    }

    /// Refine the account's status from the CLI's token file on disk. Best-effort: failures are logged.
    fn refresh_oauth_status(&self, binding: &IdentityBinding, account: &IdentityAccount, account_store: &Arc<Store>, dir: &str, sealed_shut: bool) {
        // Per spec §4.4 — cheap on-disk expiry probe. Reads the
        // CLI's token file inside the bundle dir and refines
        // the IdentityAccount's `status` so the UI can show
        // valid/expired/needs_reauth. Best-effort: probe and
        // upsert failures are logged + ignored (mirrors the
        // per-binding "log + skip" pattern). The probe runs at
        // every spawn but is a single `fs::read_to_string` +
        // JSON parse — negligible overhead.
        let now_ms = agentmux_common::time::now_ms();
        // Canonicalized (codex P2 on PR #2377): probe_oauth_status
        // only recognizes the canonical "claude"/"codex"/"openclaw"
        // strings — passing a raw alias like "claude-code" always
        // returned None, silently never refreshing an alias-bound
        // account's status or publishing identityaccounts:changed.
        let canonical_provider = resolve_provider_alias(&binding.provider);
        // A stored sign-out moves the account's agents, so it takes two looks, as every other reader of the file does.
        let probed = probe_oauth_status_twice(canonical_provider, dir, now_ms, || std::thread::sleep(std::time::Duration::from_millis(100)));
        // Self-heal a stale false-positive (Codex P1, PR #2645): the
        // macOS Keychain carve-out in oauth_probe.rs makes a missing
        // token file return `None` for `claude` on macOS instead of
        // `needs_reauth` — but an account probed BEFORE that
        // carve-out existed may already have `needs_reauth`
        // persisted from the old, buggy behavior. A `None` probe
        // never upserts anything, so without this, an already-
        // mislabeled account would stay stuck showing "reconnect"
        // forever, even though this fix landed specifically to stop
        // that. Correcting to "unknown" rather than "valid" — the
        // probe genuinely can't tell on macOS, and a false "valid"
        // would be exactly as dishonest as the "needs_reauth" this
        // is fixing. Scoped tightly to the exact carve-out
        // condition (not "any None"), so an unsupported provider's
        // genuinely-earned needs_reauth (set by some other path)
        // is never touched by this.
        let new_status: Option<&'static str> = match probed {
            // The probe takes a sealed record for a sign-in; one that would not open is not known to be good.
            _ if sealed_shut => Some("unknown"),
            Some(p) => Some(p.as_str()),
            None if canonical_provider == "claude"
                && cfg!(target_os = "macos")
                && account.status == oauth_status::NEEDS_REAUTH =>
            {
                Some("unknown")
            }
            None => None,
        };
        if let Some(new_status) = new_status {
            if account.status != new_status {
                let mut updated = account.clone();
                updated.status = new_status.to_string();
                updated.updated_at = now_ms;
                // Write back to whichever store the account was
                // actually resolved from (`bound_account`) —
                // not always id_store, since a fallback-mirror hit
                // must update the mirror, not silently create a
                // second, never-read copy in id_store.
                match account_store.identity_upsert(&updated) {
                    Ok(()) => {
                        tracing::info!(
                            target: "identity",
                            provider = %binding.provider,
                            account_id = %binding.account_id,
                            old_status = %account.status,
                            new_status,
                            "oauth probe: status updated"
                        );
                        // Publish accounts-changed so any live
                        // account list (Connectors → Accounts)
                        // refreshes its Status
                        // column without a reload — the account
                        // row itself is what changed.
                        if let Some(b) = self.broker {
                            b.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: "identity",
                            provider = %binding.provider,
                            account_id = %binding.account_id,
                            error = %e,
                            "oauth probe: identity_upsert failed — status not persisted",
                        );
                    }
                }
            }
        }
    }
}

/// Whether `binding` is an Anthropic API key linked to a Claude agent. Such a key is never put in the agent's
/// environment: the agent is pointed at the gateway's key route instead ([`inject_key_route`]).
pub(super) fn is_key_route_binding(binding: &IdentityBinding, def_provider: Option<&str>) -> bool {
    def_provider == Some("claude") && binding.provider.eq_ignore_ascii_case(crate::backend::model_gateway::catalog::KEY_ROUTE_ID)
}

/// The folder an agent on an API key runs in (the provider's default one, whatever plan it was on before), for the
/// readers that look where the spawn put it: the subagent watcher and the registration handler.
pub(super) fn key_route_dir(bindings: &[IdentityBinding], provider: &str) -> Option<std::path::PathBuf> {
    if !bindings.iter().any(|b| is_key_route_binding(b, Some(provider))) {
        return None;
    }
    let config = crate::backend::providers::get_provider(provider)?;
    crate::backend::providers::default_auth_dir(config).ok().map(std::path::PathBuf::from)
}

/// Point a Claude agent at the gateway's key route for the API-key account `binding` names: the gateway's address and
/// the agent's token, and nothing of the key, which stays in the keychain and is read by the gateway for each request.
/// A container agent is given the same: its container turn rewrites the address to one the container reaches and makes
/// the token fresh and bound to the container (`container::key_route`).
/// `Ok(true)` when the agent is set up; `Ok(false)` when it cannot be (no account, not a key, no srv address): the
/// unbound-provider gate then refuses the spawn, as for any Claude agent with no usable account.
pub(super) fn inject_key_route(
    mstore: &Store,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    instance: &AgentInstance,
    binding: &IdentityBinding,
    env_vars: &mut HashMap<String, String>,
) -> bool {
    use crate::backend::model_gateway::{catalog, launch, token};
    let account = match resolve_account_for_spawn(id_store, &binding.account_id) {
        Ok(Some((a, _))) if a.kind == "api_key" => a,
        other => {
            tracing::warn!(target: "identity", account_id = %binding.account_id, found = other.as_ref().map_or(false, |o| o.is_some()), "the API-key account for the agent can't be used; the spawn gate decides");
            return false;
        }
    };
    let Ok(Some(def)) = mstore.agent_def_get(&instance.definition_id) else { return false };
    // The gateway checks the agent's own link on every request, so a key link inherited from a template is not carried.
    let own = identity_store.agent_identity_list_for_agent(&def.id).unwrap_or_default();
    if !own.iter().any(|l| l.account_id == binding.account_id && l.provider.eq_ignore_ascii_case(catalog::KEY_ROUTE_ID)) {
        tracing::warn!(target: "identity", account_id = %binding.account_id, "an API key account is carried only for an agent linked to it itself");
        return false;
    }
    let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") else {
        tracing::warn!(target: "identity", "srv's own address is not known; the API-key account can't be used for this spawn");
        return false;
    };
    let token = token::token_for_account(&def.slug, &def.id, catalog::KEY_ROUTE_ID, &account.id);
    env_vars.extend(launch::env_for_key_route(&token, &local_url));
    // Not the folder of a plan account the agent was on: the key route has no sign-in of its own.
    if let Some(dir) = crate::backend::providers::get_provider("claude").and_then(|p| crate::backend::providers::default_auth_dir(p).ok()) {
        env_vars.insert("CLAUDE_CONFIG_DIR".to_string(), dir);
    }
    tracing::info!(target: "identity", account_id = %account.id, "pointed the agent at the gateway's key route");
    true
}

/// Step 5: the agent's own oauth-class provider needs a bound account even when no binding row exists.
pub(super) fn gate_unbound_provider(
    def_provider: Option<String>,
    injected_oauth: &HashSet<String>,
    bindings: &[IdentityBinding],
    identity_store: &Store,
    instance: &AgentInstance,
    parent_template_id: &str,
) -> Result<(), SpawnGateError> {
    // Step 5: definition-provider gate (spec §2.2 edge case). The agent's
    // own CLI provider is an oauth-class provider it is "supposed to have
    // credentials for" whether or not a binding row exists — an agent with
    // NO binding for it (never bound, or the link was cascaded away by an
    // account delete) must not silently launch on the user's global login.
    // Bindings that existed but failed were already gated inside the loop,
    // so this only fires for the genuinely-unbound case (no double logs).
    if let Some(p) = def_provider {
        if matches!(provider_class(&p), Some(ProviderClass::OAuth { .. }))
            && !crate::identity::resolver::provider::account_is_optional(&p)
            && !injected_oauth.contains(&p)
            // Canonicalized (codex P1 on PR #2377): `b.provider` is the raw
            // DB value and may still be a legacy alias even though `p` is
            // canonical — without this, a binding that failed injection for
            // an unrelated reason (already gated in `BindingInjector::inject`) would be
            // misclassified as "no binding at all" here whenever it's
            // stored under an alias.
            && !bindings.iter().any(|b| resolve_provider_alias(&b.provider) == p)
        {
            gate_oauth_failure(instance, &p, refusal_linked(identity_store, &instance.definition_id, parent_template_id, &p), "no account bound for the agent's provider")?;
        }
    }
    Ok(())
}

/// The last check: the agent can be deleted while the gate reads its definition and bindings.
pub(super) fn recheck_agent_not_deleted(mstore: &Store, instance: &AgentInstance) -> Result<(), SpawnGateError> {
    // #3577, re-checked at the gate's own exit: the instance resolved at step 1,
    // but the agent can be deleted while this function reads its definition
    // and bindings — then `def_provider` is `None`, `bindings` is empty, and
    // the earlier steps pass vacuously (#3591). The
    // only caller, `build_persistent_spawn_env`, re-checks again at its own
    // last store read; this keeps the gate correct on its own.
    if mstore.agent_was_deleted(&instance.id) {
        return Err(SpawnGateError::AgentDeleted {
            agent_id: instance.id.clone(),
        });
    }

    Ok(())
}

/// Omarchy's own copy signs in where Omarchy keeps the login, so no AgentMux account is required of it.
pub(super) fn signs_in_at_home(mstore: &Store, instance: &AgentInstance, def_provider: Option<&str>) -> bool {
    def_provider.is_some_and(|p| crate::backend::omarchy::agent_signs_in_at_home(mstore, &instance.definition_id, p))
}

/// Whether the agent runs on a model route (`model_gateway`): it is billed to the route's key and signs in nowhere, so the
/// account gate does not apply to it. A saved route that no longer validates, or that can't be read or checked, refuses the
/// spawn here: the launch would go on without it, on an account the person did not choose for this agent.
pub(super) fn on_model_route(mstore: &Store, id_store: &Store, instance: &AgentInstance) -> Result<bool, SpawnGateError> {
    use crate::backend::model_gateway::{catalog, launch};
    let unreadable = |why: String| {
        tracing::warn!(target: "identity", def_id = %instance.definition_id, %why, "identity.spawn.blocked: the saved model route can't be read or checked");
        SpawnGateError::ModelRouteUnreadable
    };
    let Some(choice) = launch::saved_choice(mstore, &instance.definition_id).map_err(unreadable)? else { return Ok(false) };
    // Checked as `launch::carry_for_block` checks it, on the harness that runs.
    let def = mstore.agent_def_get(&instance.definition_id).map_err(|e| unreadable(e.to_string()))?;
    let Some(def) = def else { return Err(unreadable("its definition is not there".to_string())) };
    match catalog::validate(&id_store.resolve_effective_provider_id(&def), &choice.route, &choice.model) {
        Ok(_) => Ok(true),
        Err(why) => {
            tracing::warn!(target: "identity", agent = %def.slug, %why, "identity.spawn.blocked: the saved model route no longer validates");
            Err(SpawnGateError::ModelRouteUnusable { route: choice.route, model: choice.model })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saved model the catalog no longer offers (an update or a rollback) refuses the start: the agent is never started on
    /// an account instead, whether it has one or not.
    #[test]
    fn a_saved_model_no_longer_offered_refuses_the_start() {
        use crate::backend::storage::content::AgentContent;
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        unbound_claude_agent(&store, "block-gone-model");
        let save = |model: &str| {
            let content = serde_json::json!({ "route": "openrouter", "model": model }).to_string();
            store.agent_content_set(&AgentContent { agent_id: "def-route".into(), content_type: crate::backend::model_gateway::launch::CONTENT_TYPE.into(), content, updated_at: 1 }).unwrap();
        };
        let gate = || super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-gone-model", &mut std::collections::HashMap::new());

        save("gone/model");
        let refused = gate().expect_err("no account and a model that is gone").to_string();
        assert!(refused.contains("gone/model"), "{refused}");

        let account = crate::backend::storage::store::IdentityAccount {
            id: "acct-own".into(), name: "Own".into(), provider: "claude".into(), kind: "pat".into(), display_name: String::new(),
            secret_ref: crate::backend::storage::store::SecretRef::Env { env_var: "SOME_TEST_KEY".into() },
            context: serde_json::json!({}), status: "unknown".into(), created_at: 0, updated_at: 0,
        };
        store.identity_upsert(&account).unwrap();
        store.agent_identity_link("def-route", "acct-own", "claude").unwrap();
        let refused = gate().expect_err("an account is no stand-in for the model that is gone").to_string();
        assert!(refused.contains("gone/model"), "{refused}");

        store.agent_identity_unlink("def-route", "claude").unwrap();
        save("deepseek/deepseek-v4-pro-0813");
        assert_eq!(gate(), Ok(()), "a model still offered starts with no account");
    }

    /// A saved route that can't be read refuses the start too: it is not taken for no route, and the linked account is not used.
    #[test]
    fn a_saved_route_that_cannot_be_read_refuses_the_start() {
        use crate::backend::storage::content::AgentContent;
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        unbound_claude_agent(&store, "block-unreadable");
        let account = crate::backend::storage::store::IdentityAccount {
            id: "acct-own".into(), name: "Own".into(), provider: "claude".into(), kind: "pat".into(), display_name: String::new(),
            secret_ref: crate::backend::storage::store::SecretRef::Env { env_var: "PATH".into() },
            context: serde_json::json!({}), status: "unknown".into(), created_at: 0, updated_at: 0,
        };
        store.identity_upsert(&account).unwrap();
        store.agent_identity_link("def-route", "acct-own", "claude").unwrap();
        store.agent_content_set(&AgentContent { agent_id: "def-route".into(), content_type: crate::backend::model_gateway::launch::CONTENT_TYPE.into(), content: "{not json".into(), updated_at: 1 }).unwrap();

        let mut env = HashMap::new();
        let gated = super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-unreadable", &mut env);
        assert_eq!(gated, Err(SpawnGateError::ModelRouteUnreadable));
        assert!(env.is_empty(), "nothing of the account is put in: {env:?}");
        let told = SpawnGateError::ModelRouteUnreadable.turn_error();
        assert!(told.contains(crate::identity::resolver::MODEL_ROUTE_UNUSABLE_MARK) && !crate::backend::reactive::is_spawn_gate_refusal(&told), "{told}");
    }

    /// A Claude agent in a pane, with an instance and no account bound.
    fn unbound_claude_agent(store: &Store, block_id: &str) -> AgentInstance {
        unbound_agent(store, block_id, "claude")
    }

    /// An agent of `provider` in a pane, with an instance and no account bound.
    fn unbound_agent(store: &Store, block_id: &str, provider: &str) -> AgentInstance {
        use crate::backend::obj::{Block, MetaMapType};
        let mut def = crate::backend::storage::agents::test_agent_def("def-route", "Routed", provider, "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        meta.insert("agentId".to_string(), serde_json::json!("def-route"));
        let mut block = Block { oid: block_id.to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
        store.insert(&mut block).unwrap();
        let instance = crate::backend::storage::agents::test_agent_instance("inst-route", "def-route", block_id, 0);
        store.instance_create(&instance).unwrap();
        instance
    }

    /// agy takes accounts, but an agent with none bound still starts on the machine's own sign-in (task #49920).
    #[test]
    fn an_agy_agent_with_no_account_is_not_stopped_by_the_gate_and_gets_nothing_injected() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        unbound_agent(&store, "block-agy-gate", "agy");
        let mut env = HashMap::new();
        let gated = super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-agy-gate", &mut env);
        assert_eq!(gated, Ok(()), "no account is needed: {gated:?}");
        assert!(env.is_empty(), "nothing of an account is set, so agy keeps the machine's sign-in: {env:?}");
    }

    #[test]
    fn omarchys_own_copy_needs_no_account_of_agentmux() {
        use crate::backend::storage::agent_cli_source::AgentCliSource;
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        unbound_claude_agent(&store, "block-at-home");
        store.agent_cli_source_set("def-route", AgentCliSource::System).unwrap();
        let mut env = HashMap::new();
        let gated = super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-at-home", &mut env);
        // Only an Omarchy computer lets it through; anywhere else the account gate holds as for any agent.
        if crate::backend::omarchy::Roots::here().is_omarchy() {
            assert_eq!(gated, Ok(()));
        } else {
            assert!(matches!(gated, Err(SpawnGateError::MissingCredentials { .. })), "{gated:?}");
        }
        assert!(env.is_empty(), "no config folder and no credential is put in: {env:?}");
    }

    #[test]
    fn an_agent_on_a_model_route_skips_the_no_account_gate_and_nothing_else() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let instance = unbound_claude_agent(&store, "block-route-gate");
        assert_eq!(on_model_route(&store, &store, &instance), Ok(false));
        let gated = super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-route-gate", &mut HashMap::new());
        assert!(matches!(gated, Err(SpawnGateError::MissingCredentials { .. })), "without a route it is the gate: {gated:?}");

        crate::backend::model_gateway::launch::set_choice(&store, "def-route", "claude", "openrouter", "").unwrap();
        assert_eq!(on_model_route(&store, &store, &instance), Ok(true));
        let mut env = HashMap::new();
        assert_eq!(super::super::inject_identity_env(store.clone(), store.clone(), store.clone(), "block-route-gate", &mut env), Ok(()));
        assert!(env.is_empty(), "no account is bound, so none is injected: {env:?}");
    }
}
