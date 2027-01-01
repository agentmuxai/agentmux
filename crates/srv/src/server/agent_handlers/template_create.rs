// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Making a user-owned agent from a seeded template: the core of the `agentdefcreatefromtemplate` RPC
//! (Phase 1 of the two-tier picker, SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md), shared with the `Agents create`
//! API (`app_api/agent_spawn/create.rs`).
//!
//! The template stays pristine; the new row carries `is_seeded = 0`. Validation:
//!  - `template_id` must resolve to a row with `is_seeded = 1`. Cloning a user-owned row would be confusing
//!    semantics; use `forkagentdefinition` for that.
//!  - `name` is non-empty, at most 200 characters, and not already taken by any `is_seeded = 0` row.

use crate::backend::mps::Broker;
use crate::backend::rpc_types::{AgentDefCreateFromTemplateResult, CommandAgentDefCreateFromTemplateData};
use crate::backend::storage::store::{IdentityAccount, Store};
use crate::backend::storage::AgentDefinition;

use super::template::{former_name_of_another, name_taken, refuse_too_close};

/// Link a new agent to the account it is created with, for its own provider: `chosen` (the account the caller
/// picked) when it is one of this channel's accounts for that provider, else the provider's only account.
/// Two or more accounts with none chosen leave it unbound: that is a choice, made in Accounts.
///
/// The launch writes this link too (`linkLaunchAccount`), but only after it has started the controller, so
/// the new agent's first spawn found no link, refused with "no credentials", and nothing started it again
/// once the link landed, while Accounts already counted the agent as using the account. The same race
/// `inherit_source_account_links` closes for a fork. Best-effort: a failure is logged and leaves the agent
/// unbound, as before. Returns the id of the account it linked, `None` when it linked none.
fn link_new_agent_account(id_store: &Store, identity_store: &Store, broker: &Broker, def: &AgentDefinition, chosen: &str) -> Option<String> {
    use crate::backend::providers::resolve_provider_alias;
    let provider = resolve_provider_alias(&def.provider);
    if provider.is_empty() {
        return None;
    }
    let same_provider = |a: &IdentityAccount| resolve_provider_alias(&a.provider) == provider;
    let chosen = chosen.trim();
    let account = if chosen.is_empty() {
        let mut mine = match id_store.identity_list(None) {
            Ok(all) => all.into_iter().filter(same_provider),
            Err(e) => {
                tracing::warn!(target: "identity", agent = %def.id, error = %e, "agentdefcreatefromtemplate: could not read the accounts; the new agent starts unbound");
                return None;
            }
        };
        match (mine.next(), mine.next()) {
            (Some(only), None) => only,
            _ => return None,
        }
    } else {
        match id_store.identity_get(chosen) {
            Ok(Some(a)) if same_provider(&a) => a,
            _ => return None,
        }
    };
    match identity_store.agent_identity_link(&def.id, &account.id, &def.provider) {
        Ok(()) => {
            tracing::info!(target: "identity", agent = %def.id, provider = %provider, "agentdefcreatefromtemplate: new agent linked to its account");
            broker.publish_event_for::<crate::backend::mps_events::AgentIdentitiesChanged>(&def.id, &(), vec![], 0);
            Some(account.id)
        }
        Err(e) => {
            tracing::warn!(target: "identity", agent = %def.id, account_id = %account.id, error = %e, "agentdefcreatefromtemplate: could not link the new agent to its account");
            None
        }
    }
}

/// Whether a new agent is linked to an account as it is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountLink {
    /// The account asked for, else the provider's only account (`link_new_agent_account`).
    Auto,
    /// None: the agent starts signed out, whatever accounts the user has, and is signed in by hand (`Agents create`
    /// with `account: none`).
    SignedOut,
}

/// Clone the template `cmd.template_id` into a new agent named `cmd.name`, linked as `AccountLink::Auto` says.
pub(crate) fn create_from_template(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    broker: &Broker,
    cmd: CommandAgentDefCreateFromTemplateData,
) -> Result<AgentDefCreateFromTemplateResult, String> {
    create_from_template_linked(mstore, id_store, identity_store, broker, cmd, AccountLink::Auto)
}

/// [`create_from_template`] with the account link chosen by the caller.
pub(crate) fn create_from_template_linked(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    broker: &Broker,
    cmd: CommandAgentDefCreateFromTemplateData,
    link: AccountLink,
) -> Result<AgentDefCreateFromTemplateResult, String> {
    let name = checked_name(&cmd.name)?;
    let all = mstore
        .agent_def_list()
        .map_err(|e| format!("agentdefcreatefromtemplate: list: {e}"))?;
    let template = seeded_template(&all, &cmd.template_id)?;
    if name_taken(&all, &name) {
        return Err(format!(
            "agentdefcreatefromtemplate: an agent named {:?} already exists",
            name
        ));
    }
    refuse_too_close(&all, &name).map_err(|e| format!("agentdefcreatefromtemplate: {e}"))?;
    if former_name_of_another(&mstore, &name, "") {
        return Err(format!("agentdefcreatefromtemplate: {name:?} still addresses another agent"));
    }

    let mut new_def = cloned_definition(id_store, template, &name, &cmd)?;
    let cli_source = crate::backend::storage::agent_cli_source::AgentCliSource::parse(cmd.cli_source.as_deref())
        .map_err(|e| format!("agentdefcreatefromtemplate: {e}"))?;
    if cli_source == crate::backend::storage::agent_cli_source::AgentCliSource::System && new_def.runtime().is_container() {
        return Err("agentdefcreatefromtemplate: a container agent cannot run the copy on this computer".to_string());
    }
    // The form offers no container for a harness with no container build; the server says the same to every other way in.
    let harness = id_store.resolve_effective_provider_id(&new_def);
    if new_def.runtime().is_container() && !crate::backend::container::acp_start::has_container_build(&harness) {
        return Err(format!("agentdefcreatefromtemplate: {}", crate::backend::container::acp_start::native_only_message(&template.name)));
    }
    mstore
        .agent_def_insert(&mut new_def)
        .map_err(|e| format!("agentdefcreatefromtemplate: insert: {e}"))?;
    if let Err(e) = mstore.agent_cli_source_set(&new_def.id, cli_source) {
        // The agent would run a copy it was not made for: take it back rather than leave it.
        let _ = mstore.agent_def_delete(&new_def.id);
        return Err(format!("agentdefcreatefromtemplate: cli source: {e}"));
    }
    if let Some(bundle_ids) = cmd.bundle_ids.as_deref().filter(|ids| !ids.is_empty()) {
        mstore
            .agent_bundles_set(&new_def.id, bundle_ids)
            .map_err(|e| format!("agentdefcreatefromtemplate: bundles: {e}"))?;
    }

    // The account first: the stub carries it, because a My Agents list filtered to an account matches on the row's
    // `identity_id`, and a stub without it is left out of that list until the agent's first launch.
    // None for Omarchy's own copy: its account is the one chosen in Omarchy, and a linked one would replace it.
    let at_home = crate::backend::omarchy::agent_signs_in_at_home(mstore, &new_def.id, &new_def.provider);
    let account = match link {
        AccountLink::Auto if !at_home => link_new_agent_account(id_store, identity_store, broker, &new_def, cmd.identity_id.as_deref().unwrap_or("")),
        AccountLink::Auto | AccountLink::SignedOut => None,
    };

    // The stub instance that makes the agent visible in My Agents (`make_stub_for_account`, as `agent.define` writes
    // it). The picker launches right after creating, but `Agents create` does not, and a definition alone is not a
    // row `ListRecentSessions` lists. Best-effort: the definition is committed, so a failed stub only means the agent
    // appears at its first launch.
    if let Err(e) = crate::server::app_api::agent_define::make_stub_for_account(
        mstore,
        &new_def.id,
        &new_def.name,
        agentmux_common::time::now_ms(),
        account.as_deref().unwrap_or(""),
    ) {
        tracing::warn!(agent = %new_def.id, error = %e, "agentdefcreatefromtemplate: the stub instance failed; the agent appears at its first launch");
    }

    if !cmd.greeted.unwrap_or(false) {
        list_for_introduction(mstore, &new_def.id);
    }

    broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);

    let resp = AgentDefCreateFromTemplateResult {
        definition_id: new_def.id.clone(),
        identity_id: cmd.identity_id.filter(|_| !at_home).unwrap_or_default(),
        memory_id: cmd.memory_id.unwrap_or_default(),
        slug: new_def.slug.clone(),
    };
    tracing::info!(
        template_id = %cmd.template_id,
        new_definition_id = %new_def.id,
        new_name = %new_def.name,
        "agentdefcreatefromtemplate: cloned template into user agent"
    );
    Ok(resp)
}

/// A new agent has not introduced itself: its first turn carries the introduction (`backend::agent_intro`).
/// Best-effort: without the row the agent only skips it.
fn list_for_introduction(mstore: &Store, agent_id: &str) {
    if let Err(e) = mstore.agent_intro_set_pending(agent_id, agentmux_common::time::now_ms()) {
        tracing::warn!(agent = %agent_id, error = %e, "agentdefcreatefromtemplate: couldn't list the new agent for its introduction");
    }
}

/// The name as stored: trimmed, non-empty, at most 200 characters.
fn checked_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().to_string();
    if name.is_empty() {
        return Err("agentdefcreatefromtemplate: name must be non-empty".into());
    }
    if name.chars().count() > 200 {
        return Err(
            "agentdefcreatefromtemplate: name must be ≤200 characters".into(),
        );
    }
    Ok(name)
}

/// The row `template_id` names, which must be a seeded template.
fn seeded_template<'a>(all: &'a [AgentDefinition], template_id: &str) -> Result<&'a AgentDefinition, String> {
    let template = all
        .iter()
        .find(|a| a.id == template_id)
        .ok_or_else(|| {
            format!(
                "agentdefcreatefromtemplate: template {} not found",
                template_id
            )
        })?;
    if template.is_seeded != 1 {
        return Err(format!(
            "agentdefcreatefromtemplate: {} is not a seeded template (is_seeded={})",
            template_id, template.is_seeded
        ));
    }
    Ok(template)
}

/// The new row: what the template keeps, with the caller's choices applied and the opt-in settings reset.
fn cloned_definition(
    id_store: &Store,
    template: &AgentDefinition,
    name: &str,
    cmd: &CommandAgentDefCreateFromTemplateData,
) -> Result<AgentDefinition, String> {
    let now = agentmux_common::time::now_ms();
    // Runtime is the user's instantiation-time choice, not a
    // template property. When supplied, the clone records it
    // (and the matching `environment`); empty falls back to
    // the template's value for back-compat with older callers.
    let chosen_agent_type = match cmd.agent_type.as_deref().unwrap_or("").trim() {
        "host" | "container" => cmd.agent_type.as_deref().unwrap_or("").trim().to_string(),
        _ => template.agent_type.clone(),
    };
    let chosen_environment = if crate::backend::runtime_adapter::RuntimeKind::of_agent_type(&chosen_agent_type).is_container() {
        "docker".to_string()
    } else {
        "local".to_string()
    };
    // Template's EFFECTIVE provider, from the shared resolver
    // (#2594; SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1). Used for both the vendor-base-url
    // validation below and the clone's own `provider` field so
    // the two can't disagree with each other.
    let effective_provider = id_store.resolve_effective_provider_id(template);
    // Model vendor base URL: `None` (omitted) inherits the
    // template's own value (the only behavior before this
    // field existed on this RPC); `Some(url)` overrides it,
    // including `Some("")` to explicitly clear a
    // template-inherited override. Same validation `agent.define`
    // already applies — rejected unless the template's provider
    // declares `base_url_env_var`.
    let chosen_model_vendor_base_url = match &cmd.model_vendor_base_url {
        Some(url) => {
            crate::server::app_api::validate_vendor_base_url(&effective_provider, url)
                .map_err(|e| format!("agentdefcreatefromtemplate: {e}"))?;
            url.clone()
        }
        None => template.model_vendor_base_url.clone(),
    };
    let chosen_container_image = super::template_image::chosen_container_image(cmd.container_image.as_deref(), &chosen_agent_type, &template.container_image)
        .map_err(|e| format!("agentdefcreatefromtemplate: {e}"))?;
    crate::backend::reserved_names::check_all(&[name]).map_err(|e| format!("agentdefcreatefromtemplate: {e}"))?;
    Ok(AgentDefinition {
        id: uuid::Uuid::new_v4().to_string(),
        // agent_def_insert derives a unique slug from the name when this is empty + collision-resolves.
        slug: String::new(),
        name: name.to_string(),
        icon: template.icon.clone(),
        provider: effective_provider.clone(),
        description: template.description.clone(),
        // Force re-allocation of the per-agent working
        // directory at first launch via the new slug —
        // matches forkagentdefinition's behaviour.
        working_directory: String::new(),
        shell: template.shell.clone(),
        provider_flags: template.provider_flags.clone(),
        // Users opt in to auto-start explicitly; cloning
        // shouldn't carry it over (mirrors fork).
        auto_start: 0,
        restart_on_crash: template.restart_on_crash,
        idle_timeout_minutes: template.idle_timeout_minutes,
        created_at: now,
        agent_type: chosen_agent_type,
        environment: chosen_environment,
        agent_bus_id: String::new(),
        is_seeded: 0,
        accounts: String::new(),
        parent_id: template.id.clone(),
        branch_label: String::new(),
        updated_at: now,
        // New user-owned agent starts visible. Phase 2
        // (Q2 Decision Y) — hide applies only to seeded
        // templates, never to user-owned agents.
        user_hidden: 0,
        // The template's image unless the picker chose one (above), so container-type
        // templates still propagate theirs to user-cloned agents.
        container_image: chosen_container_image,
        container_volumes: template.container_volumes.clone(),
        container_name: String::new(),
        use_ambient_login: 0,
        model_vendor_base_url: chosen_model_vendor_base_url,
        memory_id: String::new(),
        // Fail-closed default, not inherited from the template —
        // same convention as auto_start/use_ambient_login above
        // (opt-in settings reset on a fresh clone, not carried
        // over).
        seat: None,
        steward: None,
        conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
    })
}
