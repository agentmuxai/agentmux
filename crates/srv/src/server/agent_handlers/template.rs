// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::sync::Arc;


use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE,
    CommandAgentDefCreateFromTemplateData,
    // Two-tier picker — Phase 2 (SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md
    // Q2 Decision Y: hide templates).
    COMMAND_AGENT_DEF_HIDE, COMMAND_AGENT_DEF_UNHIDE,
    COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES,
    CommandAgentDefHideData, AgentDefHideResult,
    COMMAND_FORK_AGENT_DEFINITION,
    COMMAND_FORK_AGENT_DEFINITION_SUGGEST,
    CommandForkAgentDefinitionSuggestData, ForkAgentDefinitionSuggestResult,
    CommandForkAgentDefinitionData, CommandListHiddenTemplatesData,
    COMMAND_RENAME_AGENT_DEFINITION_TITLE,
    CommandRenameAgentDefinitionTitleData,
};
use crate::backend::storage::{AgentDefinition, AgentContent, AgentSkill};
use crate::backend::storage::store::Store;

use super::super::AppState;
use super::template_create::create_from_template;

/// Link a new fork to the account its source runs on, for the fork's own
/// provider: the source's own links, or its template's when it has none
/// (`effective_identity_links`, the spawn gate's rule). Every caller of
/// `forkagentdefinition` launches the fork on its source's account
/// (`quick-fork.ts`; `AgentPicker.tsx`'s `handleFork`), but the launch wrote
/// that link only after its first spawn. A quick fork resumes its source's
/// conversation, so that spawn runs at launch, and it was refused with "no
/// credentials" until the link landed. Writing it here means a fork never
/// exists without it.
///
/// Links for other providers are not copied, matching what those callers
/// write. A source with no account leaves the fork unbound: its first spawn
/// gets the ordinary bind-an-account refusal. Best-effort: a failure is
/// logged and leaves the fork unbound, as forks were before.
fn inherit_source_account_links(
    mstore: &Store,
    identity_store: &Store,
    source: &AgentDefinition,
    fork: &AgentDefinition,
) -> usize {
    use crate::backend::providers::resolve_provider_alias;
    let fork_provider = resolve_provider_alias(&fork.provider);
    let links = match crate::identity::resolver::effective_identity_links(mstore, identity_store, source) {
        Ok(links) => links,
        Err(e) => {
            tracing::warn!(
                target: "identity",
                source = %source.id,
                fork = %fork.id,
                error = %e,
                "forkagentdefinition: could not read the source's account links; the fork starts unbound"
            );
            return 0;
        }
    };
    let mut copied = 0;
    for link in links.iter().filter(|l| resolve_provider_alias(&l.provider) == fork_provider) {
        match identity_store.agent_identity_link(&fork.id, &link.account_id, &link.provider) {
            Ok(()) => copied += 1,
            Err(e) => tracing::warn!(
                target: "identity",
                source = %source.id,
                fork = %fork.id,
                account_id = %link.account_id,
                error = %e,
                "forkagentdefinition: could not link the fork to its source's account"
            ),
        }
    }
    if copied > 0 {
        tracing::info!(
            target: "identity",
            source = %source.id,
            fork = %fork.id,
            provider = %fork_provider,
            "forkagentdefinition: fork linked to its source's account"
        );
    }
    copied
}

/// Resolve a definition's **fork**-lineage root by walking `parent_id`.
///
/// `parent_id` is overloaded in this schema: `agentdefcreatefromtemplate`
/// sets it to the *template's* id for every freshly-instantiated user
/// agent (see that handler below), not just `forkagentdefinition`'s actual
/// forks — so two unrelated agents both created fresh from the same
/// template share a `parent_id`, but are not forks of each other. The one
/// field that reliably distinguishes an actual fork is `branch_label`:
/// `forkagentdefinition` always sets it (non-empty); `agentdefcreatefromtemplate`
/// always leaves it empty. Walk upward only while the current node is
/// itself a fork (non-empty `branch_label`); stop at the first non-fork
/// ancestor (a template, or a first-generation user agent) — that's the
/// lineage's root for fork-counting purposes. Confirmed bug this fixes
/// (Codex's review of PR #2721, docs/specs/SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md
/// §2): the naming rule requires a flat, lineage-wide counter ("AgentX #2"
/// → "AgentX #3"), but the previous `parent_id == source_id` filter only
/// counted immediate children, so forking a fork produced "AgentX #2 #2".
fn fork_lineage_root_id(defs: &[AgentDefinition], start_id: &str) -> String {
    let mut current = start_id.to_string();
    loop {
        match defs.iter().find(|a| a.id == current) {
            Some(def) if !def.branch_label.is_empty() && !def.parent_id.is_empty() => {
                current = def.parent_id.clone();
            }
            _ => return current,
        }
    }
}

/// The definition at the root of `source`'s fork lineage (see
/// `fork_lineage_root_id`); `source` itself if the root can't be found.
fn fork_lineage_root<'a>(defs: &'a [AgentDefinition], source: &'a AgentDefinition) -> &'a AgentDefinition {
    let root_id = fork_lineage_root_id(defs, &source.id);
    defs.iter().find(|a| a.id == root_id).unwrap_or(source)
}

/// Whether a user agent (not a seeded template) already goes by `name`,
/// case-insensitively: as its name, or as its branch label, which is what a
/// renamed fork shows. Names are unique among user agents: the picker lists
/// them by name, and name-keyed registrations collide otherwise. A launched
/// agent's instance name is the store's to check (`agents_matching_name`).
pub(super) fn name_taken(defs: &[AgentDefinition], name: &str) -> bool {
    defs.iter().any(|a| a.is_seeded == 0 && (a.name.eq_ignore_ascii_case(name) || a.branch_label.eq_ignore_ascii_case(name)))
}

/// Refuse a new agent's `name` when it would give it another user agent's folder or address (`Zed Bot`, `Zed-Bot` and
/// `zed.bot` come to one). The other's stored folder counts too: a rename leaves it as it was.
pub(super) fn refuse_too_close(defs: &[AgentDefinition], name: &str) -> Result<(), String> {
    use agentmux_common::slug::{agent_route_name, path_slug};
    let (route, folder) = (agent_route_name(name), path_slug(name));
    let its_folder = format!("/agents/{folder}");
    // A name with nothing to route by (another script, symbols) routes to a stand-in that all such names would share, which
    // says nothing about two of them: their folders still do.
    let routed = |n: &str| n.chars().any(|c| c.is_ascii_alphanumeric() || c == '_');
    let same_route = |other: &str| routed(name) && routed(other) && agent_route_name(other).eq_ignore_ascii_case(&route);
    let close = |other: &str| !other.trim().is_empty() && (same_route(other) || path_slug(other) == folder);
    let other = defs.iter().filter(|a| a.is_seeded == 0).find(|a| {
        close(&a.name) || close(&a.branch_label) || close(&a.slug) || a.working_directory.replace('\\', "/").trim_end_matches('/').to_lowercase().ends_with(&its_folder)
    });
    match other {
        Some(a) => Err(format!("{name:?} is too close to the agent {:?}: the two would share a folder or an address. Pick a different name", a.name)),
        None => Ok(()),
    }
}

/// `name_taken`, or the store's own name resolution finds it (slug, name,
/// a launched agent's instance name, or a slug an agent was renamed from):
/// every name a fork could take is checked against both, automatic or typed
/// (#4746). So is the name it would be addressed by, its route name: a former
/// slug or display name stays reserved for its agent
/// (`SPEC_FORK_SLUG_MIGRATION_2026_10_22.md` Phase 1; `former_names`).
fn name_in_use(store: &crate::backend::storage::store::Store, defs: &[AgentDefinition], name: &str) -> bool {
    name_taken(defs, name)
        || store.agents_matching_name(name).map(|m| !m.is_empty()).unwrap_or(false)
        || store.former_name_reserved(name)
}

/// Whether no agent goes by `name` and no agent was renamed from it: the name a new agent may take.
pub(crate) fn name_available(store: &crate::backend::storage::store::Store, name: &str) -> bool {
    let defs = store.agent_def_list().unwrap_or_default();
    !name_in_use(store, &defs, name)
}

/// Whether `name` addresses an agent other than `own_id` as a name it was
/// renamed from, so no other agent may take it as a display name.
pub(super) fn former_name_of_another(store: &crate::backend::storage::store::Store, name: &str, own_id: &str) -> bool {
    store.former_name_listers(name).map(|l| l.iter().any(|uid| uid != own_id)).unwrap_or(true)
}

/// Build the flat, lineage-wide "#N" auto-suggestion for forking `source`.
///
/// The name is built from the lineage **root's** name, not `source`'s own
/// (possibly already-suffixed) name — forking "AgentX #2" gives "AgentX #3",
/// not "AgentX #2 #3" (`SPEC_AGENT_NAMING_AND_ADDRESSING_HOST_LAN_WAN_2026_08_22.md`
/// §4.5). The number is one past the highest "#N" any fork in the lineage
/// already carries, or any deleted agent carried (`retired`, the store's
/// `retired_agent_names`), not a count of the live ones: a count handed a
/// deleted fork's number to the next fork, so two agents could share a name
/// over time, and live ones too while a later fork still had it
/// (REPORT_FORK_AGENT_ISOLATION_2026_10_12.md F4). A live fork's number is its
/// name's trailing " #N", whatever its prefix, so renaming the root keeps the
/// count; a deleted name counts under the root's current name, compared
/// lowercased as it was tombstoned, and under each of the root's former names
/// (`root_former`), so renaming the root after deleting forks keeps them
/// counted too. A name `taken` says is in use is skipped.
fn suggest_fork_name(
    defs: &[AgentDefinition],
    retired: &[String],
    root_former: &[String],
    source: &AgentDefinition,
    taken: impl Fn(&str) -> bool,
) -> String {
    let root = fork_lineage_root(defs, source);
    let prefix = format!("{} #", root.name);
    let suffix = |name: &str| name.rsplit_once(" #")?.1.trim().parse::<u32>().ok();
    let live = defs
        .iter()
        .filter(|a| a.is_seeded == 0 && !a.branch_label.is_empty() && fork_lineage_root_id(defs, &a.id) == root.id)
        .filter_map(|a| suffix(&a.name));
    let retired_prefixes: Vec<String> =
        std::iter::once(&root.name).chain(root_former).map(|n| format!("{n} #").to_lowercase()).collect();
    let deleted = retired.iter().filter_map(|n| {
        let n = n.to_lowercase();
        retired_prefixes.iter().find_map(|p| n.strip_prefix(p.as_str())?.trim().parse::<u32>().ok())
    });
    let highest = live.chain(deleted).max().unwrap_or(1);
    let mut n = highest.max(1) + 1;
    while taken(&format!("{prefix}{n}")) {
        n += 1;
    }
    format!("{prefix}{n}")
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // agentdefcreatefromtemplate → clone a seeded template into a new
    // user-owned definition (Phase 1 two-tier picker —
    // SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md). The template stays
    // pristine; the new row carries `is_seeded = 0`. Returns the new
    // definition_id so the frontend can immediately launch.
    //
    // Validation rules:
    //  - `template_id` MUST resolve to a row with `is_seeded = 1`.
    //    Cloning a user-owned row would be confusing semantics — use
    //    the existing `forkagentdefinition` RPC for that case.
    //  - `name` non-empty, ≤200 chars, and not already taken by any
    //    `is_seeded = 0` row. Avoids collisions in the picker's
    //    "My Agents" list.
    let state_act = state.clone();
    engine.register_typed(COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE, move |cmd: CommandAgentDefCreateFromTemplateData, _ctx| {
        let state = state_act.clone();
        async move { create_from_template(&state.mstore, &state.id_store, &state.identity_store, &state.broker, cmd) }
    });

    // Registered through `register_typed` (rather than `register_handler`) so each command's request/response
    // pair lands in the engine's `RpcSchema` (`backend/rpc/schema.rs`).
    let state_hide = state.clone();
    engine.register_typed(COMMAND_AGENT_DEF_HIDE, move |cmd: CommandAgentDefHideData, _ctx| {
        let state = state_hide.clone();
        async move { agent_def_hide(&state, cmd) }
    });

    let state_unhide = state.clone();
    engine.register_typed(COMMAND_AGENT_DEF_UNHIDE, move |cmd: CommandAgentDefHideData, _ctx| {
        let state = state_unhide.clone();
        async move { agent_def_unhide(&state, cmd) }
    });

    let state_lh = state.clone();
    engine.register_typed(
        COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES,
        // `Option<_>`, not the bare struct — see the type's own comment:
        // it is what makes both no-argument encodings (`{}` and `null`)
        // deserialize, which a typed registration otherwise cannot do.
        move |_req: Option<CommandListHiddenTemplatesData>, _ctx| {
            let state = state_lh.clone();
            async move { list_hidden_templates(&state) }
        },
    );

    let state_fork = state.clone();
    engine.register_typed(COMMAND_FORK_AGENT_DEFINITION, move |cmd: CommandForkAgentDefinitionData, _ctx| {
        let state = state_fork.clone();
        async move { fork_agent_definition(&state, cmd) }
    });

    let state_sug = state.clone();
    engine.register_typed(COMMAND_FORK_AGENT_DEFINITION_SUGGEST, move |cmd: CommandForkAgentDefinitionSuggestData, _ctx| {
        let state = state_sug.clone();
        async move { fork_suggest(&state, cmd) }
    });

    // The title of a fork/agent tab (`rename.rs`, shared with `Agents rename`).
    let state_rn = state.clone();
    engine.register_typed(
        COMMAND_RENAME_AGENT_DEFINITION_TITLE,
        move |cmd: CommandRenameAgentDefinitionTitleData, _ctx| {
            let state = state_rn.clone();
            async move {
                super::rename::rename_title(&state, &cmd.id, &cmd.title, false)
                    .await
                    .map(|(def, _)| def).map_err(|e| format!("renameagentdefinitiontitle: {e}"))
            }
        },
    );
}

/// agentdefhide → set user_hidden = 1 on a seeded template, so it
/// disappears from the picker's "+ New from template" tier. Phase 2
/// (Q2 Decision Y) of SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md.
///
/// Validation:
///  - `definition_id` MUST exist. Missing → returns `{ ok: false }`.
///  - The row MUST be a seeded template (`is_seeded = 1`). User-owned
///    rows reject with a hard error — they have their own delete path
///    and a hide flag on them would be misleading.
///
/// Broadcasts `agents:changed` so the picker refetches and the card
/// disappears (existing list query already excludes hidden by default).
pub(crate) fn agent_def_hide(state: &AppState, cmd: CommandAgentDefHideData) -> Result<AgentDefHideResult, String> {
    let ok = state
        .mstore
        .agent_def_set_hidden(&cmd.definition_id, true)
        .map_err(|e| format!("agentdefhide: {e}"))?;
    if ok {
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
        tracing::info!(definition_id = %cmd.definition_id, "agentdefhide: hid template");
    }
    Ok(AgentDefHideResult { ok })
}

/// agentdefunhide → set user_hidden = 0 on a seeded template,
/// bringing it back into the picker. Same validation + broadcast as
/// agentdefhide. Phase 2 of the two-tier picker spec.
pub(crate) fn agent_def_unhide(state: &AppState, cmd: CommandAgentDefHideData) -> Result<AgentDefHideResult, String> {
    let ok = state
        .mstore
        .agent_def_set_hidden(&cmd.definition_id, false)
        .map_err(|e| format!("agentdefunhide: {e}"))?;
    if ok {
        state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
        tracing::info!(definition_id = %cmd.definition_id, "agentdefunhide: unhid template");
    }
    Ok(AgentDefHideResult { ok })
}

/// agentdeflisthiddentemplates → templates the user has hidden
/// (is_seeded = 1 AND user_hidden = 1). Used by the settings panel
/// to render the unhide list. The picker proper never calls this —
/// it uses `listagents` with the default-filter-out behaviour.
pub(crate) fn list_hidden_templates(state: &AppState) -> Result<Vec<AgentDefinition>, String> {
    let agents = state.mstore.agent_def_list().map_err(|e| format!("agentdeflisthiddentemplates: {e}"))?;
    Ok(agents.into_iter().filter(|a| a.is_seeded == 1 && a.user_hidden == 1).collect())
}

/// forkagentdefinition → a copy of the source definition under a branch label.
pub(crate) fn fork_agent_definition(state: &AppState, cmd: CommandForkAgentDefinitionData) -> Result<AgentDefinition, String> {
    // Before anything is made: a fork that is to carry history and could not be given it is not made.
    if cmd.carries_history == Some(true) {
        crate::backend::agent_session::fork_history::refuse_without_history_key()?;
    }
    // An agent on a removed harness is copied onto an offered one (`template_switch`); any other fork keeps its provider.
    let fork = match cmd.provider.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(provider) => super::template_switch::switch_removed_harness(&state.mstore, &state.id_store, &state.identity_store, &cmd.source_id, provider)?,
        None => fork_definition(&state.mstore, &state.id_store, &state.identity_store, &cmd.source_id, &cmd.branch_label)?,
    };
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    Ok(fork)
}

/// forkagentdefinitionsuggest → the branch label a fork of the source would get (read-only — no mutation).
pub(crate) fn fork_suggest(state: &AppState, cmd: CommandForkAgentDefinitionSuggestData) -> Result<ForkAgentDefinitionSuggestResult, String> {
    let mstore = &state.mstore;
    let all = mstore.agent_def_list().map_err(|e| format!("forkagentdefinitionsuggest: {e}"))?;
    let source = all
        .iter()
        .find(|a| a.id == cmd.source_id)
        .ok_or_else(|| format!("forkagentdefinitionsuggest: source not found: {}", cmd.source_id))?;

    let root_former = mstore.agent_former_names(&fork_lineage_root(&all, source).id).unwrap_or_default();
    let suggested_label = suggest_fork_name(&all, &mstore.retired_agent_names().unwrap_or_default(), &root_former, source, |n| {
        name_in_use(mstore, &all, n)
    });

    Ok(ForkAgentDefinitionSuggestResult { suggested_label })
}

/// The `[AgentMux]` note an agent gets when it is renamed. Both names come
/// from the user, so they are quoted.
pub(crate) fn renamed_note(old: &str, new: &str) -> String {
    let sign_as = crate::backend::reactive::sanitize::route_name(new).unwrap_or_else(|| new.to_string());
    let body = format!(
        "You were renamed from {old} to {new}. Your agent id, signing keys and workspace folder are unchanged.          Sign new PR titles and Agent: lines as {sign_as}; your startup files catch up when you are next launched."
    );
    format!("[AgentMux] {}", crate::backend::reactive::sanitize::quote_in_system_note(&body))
}

/// Fork `source_id` into a new definition: its content, skills, provider and
/// flags, linked to its account, with a fresh id, workspace, bus id and own
/// bundle, recorded as the source's fork. `branch_label` is the fork's name;
/// empty picks the next free `Name #N`. The `forkagentdefinition` RPC (the
/// user's forks) creates forks here; the history is copied separately, by
/// `copyforkhistory`, once the fork is known to continue the parent's
/// conversation ("Fork, spawn and worker" in `mod.rs`). The caller publishes
/// `AgentsChanged`.
pub(crate) fn fork_definition(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    source_id: &str,
    branch_label: &str,
) -> Result<AgentDefinition, String> {
    copy_definition(mstore, id_store, identity_store, source_id, branch_label, true)
}

/// A new agent built from `source_id`'s definition, as [`fork_definition`]
/// builds one, but not a fork (`as_fork: false`): no lineage, so it isn't among
/// the source's forks, a slug of its own `name` (required), and no account
/// link, which the caller makes. The `Agents` `spawn` action's workers
/// (`app_api/agent_spawn.rs`): a worker is a new agent, not a fork. It gets
/// the leader's definition and a brief, never the leader's conversation
/// ("Fork, spawn and worker" in `mod.rs`).
pub(crate) fn copy_definition(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    source_id: &str,
    branch_label: &str,
    as_fork: bool,
) -> Result<AgentDefinition, String> {
    if !as_fork && branch_label.trim().is_empty() {
        return Err("forkagentdefinition: a new agent needs a name".to_string());
    }
    // Find the source definition by id.
    let all_defs = mstore
        .agent_def_list()
        .map_err(|e| format!("forkagentdefinition: {e}"))?;
    let source = all_defs
        .iter()
        .find(|a| a.id == source_id)
        .cloned()
        .ok_or_else(|| format!("forkagentdefinition: source not found: {}", source_id))?;

    // Build a new definition that shares the source's content but
    // has a fresh id/slug and records the lineage. Seed-bit is
    // cleared — forks are always user-owned, not built-in.
    let now = agentmux_common::time::now_ms();
    let root = fork_lineage_root(&all_defs, &source);
    let fork_name = copy_name(mstore, &all_defs, &source, root, branch_label, as_fork)?;
    let label = if branch_label.is_empty() { fork_name.clone() } else { branch_label.to_string() };
    // The root's slug and this fork's label: never the source's
    // slug, which chained every generation (`loap-loap-2-loap-3`).
    // Not a fork: empty, so `agent_def_insert` derives it from the name.
    let fork_slug = if as_fork { agentmux_common::slug::fork_slug(&root.slug, &root.name, &label) } else { String::new() };
    // Source's EFFECTIVE provider, from the shared resolver
    // (#2594; same as the create-from-template clone site).
    let effective_provider = id_store.resolve_effective_provider_id(&source);
    // Before anything is made: a route that can't be used refuses the fork. A worker is given its route by its caller.
    let route = if as_fork { route_to_carry(mstore, &source, &effective_provider)? } else { None };
    let mut fork = copied_row(&source, effective_provider, fork_name, fork_slug, (as_fork, &label), now);
    mstore
        .agent_def_insert(&mut fork)
        .map_err(|e| format!("forkagentdefinition: {e}"))?;
    // A copy runs the same copy of its CLI as its source: AgentMux's own, or the one on this computer.
    if let Err(e) = mstore.agent_cli_source_set(&fork.id, mstore.agent_cli_source_get(&source.id)) {
        tracing::warn!(agent = %fork.id, error = %e, "forkagentdefinition: could not copy the CLI source; the copy runs AgentMux's own");
    }
    // Before the fork is returned, so its first spawn already
    // finds the account (see the function's doc comment). A new agent's
    // caller links the account it chose.
    if as_fork {
        inherit_source_account_links(mstore, identity_store, &source, &fork);
    }
    copy_content_and_skills(mstore, &source, &fork, now)?;
    if let Some(c) = route {
        crate::backend::model_gateway::launch::set_choice(mstore, &fork.id, &fork.provider, &c.route, &c.model)
            .map_err(|e| format!("forkagentdefinition: its model route could not be set: {e}"))?;
    }
    mstore
        .agent_copy_bundles_and_skills(identity_store, &source.id, &fork.id, now)
        .map_err(|e| format!("forkagentdefinition bundles and skills: {e}"))?;
    // A fork is the same agent again; a worker gets its leader's instructions and skills, not what it can reach.
    if as_fork {
        mstore
            .agent_copy_connectors(identity_store, &source.id, &fork.id, now)
            .map_err(|e| format!("forkagentdefinition connectors: {e}"))?;
    }
    Ok(fork)
}

/// The model route a fork takes from `source`, checked for `harness`. A fork stays where its source is: its copy of the
/// conversation is never sent to the account's own sign-in instead, so a route that can't be used refuses the fork. A removed
/// or replaced harness never ran on a route, so its agent has none to take.
fn route_to_carry(mstore: &Store, source: &AgentDefinition, harness: &str) -> Result<Option<crate::backend::model_gateway::launch::Choice>, String> {
    use crate::backend::providers::{retired_reason, superseded_by};
    if retired_reason(harness).is_some() || superseded_by(harness).is_some() {
        return Ok(None);
    }
    let saved = crate::backend::model_gateway::launch::saved_choice(mstore, &source.id)
        .map_err(|e| format!("forkagentdefinition: {}'s saved model route can't be read ({e}). Pick a model for it, then fork it.", source.name))?;
    let Some(choice) = saved else { return Ok(None) };
    crate::backend::model_gateway::catalog::validate(harness, &choice.route, &choice.model)
        .map_err(|e| format!("forkagentdefinition: {}'s model route can't be used: {e}. Pick another model for it, then fork it.", source.name))?;
    Ok(Some(choice))
}

/// The new definition's name: the label it was given (checked against the reserved and taken names), or the next
/// free lineage-wide "Name #N" when none was.
///
/// `branch_label` is the fork's full display name when provided. When empty, auto-generate a flat, lineage-wide
/// "Name #N" (see suggest_fork_name's doc comment).
fn copy_name(
    mstore: &Store,
    all_defs: &[AgentDefinition],
    source: &AgentDefinition,
    root: &AgentDefinition,
    branch_label: &str,
    as_fork: bool,
) -> Result<String, String> {
    let fork_name = if branch_label.is_empty() {
        let root_former = mstore.agent_former_names(&root.id).unwrap_or_default();
        // A number whose fork slug is a former slug is skipped too.
        suggest_fork_name(all_defs, &mstore.retired_agent_names().unwrap_or_default(), &root_former, source, |n| {
            name_in_use(mstore, all_defs, n)
                || (as_fork && mstore.former_name_reserved(&agentmux_common::slug::fork_slug(&root.slug, &root.name, n)))
        })
    } else {
        branch_label.to_string()
    };
    if !branch_label.is_empty() { crate::backend::reserved_names::check_all(&[&fork_name]).map_err(|e| format!("forkagentdefinition: {e}"))?; }
    if !branch_label.is_empty() && name_in_use(mstore, all_defs, &fork_name) {
        return Err(format!("forkagentdefinition: an agent named {fork_name:?} already exists"));
    }
    Ok(fork_name)
}

/// The copy's row before it is inserted: what the source keeps, a fresh id, and the opt-in settings reset.
/// `lineage` is whether it is a fork, and its label.
fn copied_row(
    source: &AgentDefinition,
    effective_provider: String,
    fork_name: String,
    fork_slug: String,
    lineage: (bool, &str),
    now: i64,
) -> AgentDefinition {
    let (as_fork, label) = lineage;
    AgentDefinition {
        id: uuid::Uuid::new_v4().to_string(),
        slug: fork_slug,
        name: fork_name,
        icon: source.icon.clone(),
        provider: effective_provider,
        description: source.description.clone(),
        working_directory: String::new(), // force re-resolve via agentmuxHome()
        shell: source.shell.clone(),
        provider_flags: source.provider_flags.clone(),
        auto_start: 0, // forks don't auto-start; explicit launch only
        restart_on_crash: source.restart_on_crash,
        idle_timeout_minutes: source.idle_timeout_minutes,
        created_at: now,
        agent_type: source.agent_type.clone(),
        environment: source.environment.clone(),
        agent_bus_id: String::new(), // fresh bus id so broadcasts don't cross
        is_seeded: 0,
        accounts: String::new(),
        parent_id: if as_fork { source.id.clone() } else { String::new() },
        branch_label: if as_fork { label.to_string() } else { String::new() },
        updated_at: now,
        user_hidden: 0,
        // Forks inherit container config from source so forked container agents
        // retain their image and volumes.
        container_image: source.container_image.clone(),
        container_volumes: source.container_volumes.clone(),
        container_name: String::new(),
        use_ambient_login: 0,
        model_vendor_base_url: source.model_vendor_base_url.clone(),
        memory_id: String::new(),
        // Fail-closed default, not inherited from source — same
        // convention as use_ambient_login above (opt-in
        // settings reset on a fork, not carried
        // over, even though other config like container image
        // and model vendor IS inherited).
        seat: None,
        steward: None,
        conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
    }
}

/// Deep-copy content blobs + skills from source. Cascade foreign keys on the source are unaffected — we're
/// copying out, not moving.
fn copy_content_and_skills(mstore: &Store, source: &AgentDefinition, fork: &AgentDefinition, now: i64) -> Result<(), String> {
    let source_contents = mstore
        .agent_content_get_all(&source.id)
        .map_err(|e| format!("forkagentdefinition content: {e}"))?;
    // A fork of a worker isn't its leader's worker (`agent_spawn::WORKER_OF_CONTENT`), nor made by the agent that made the source.
    // A template has no backdrop to hand down: the new agent follows its own border.
    let kept = |content_type: &str| source.is_seeded == 0 || content_type != crate::backend::agent_backdrop::CONTENT_TYPE;
    for c in source_contents.into_iter().filter(|c| !crate::server::app_api::agent_spawn::written_only_by_srv(&c.content_type) && kept(&c.content_type)) {
        let new_content = AgentContent {
            agent_id: fork.id.clone(),
            content_type: c.content_type,
            content: c.content,
            updated_at: now,
        };
        mstore
            .agent_content_set(&new_content)
            .map_err(|e| format!("forkagentdefinition content: {e}"))?;
    }
    let source_skills = mstore
        .agent_skill_list(&source.id)
        .map_err(|e| format!("forkagentdefinition skills: {e}"))?;
    for s in source_skills {
        let new_skill = AgentSkill {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: fork.id.clone(),
            name: s.name,
            trigger: s.trigger,
            skill_type: s.skill_type,
            description: s.description,
            content: s.content,
            created_at: now,
        };
        mstore
            .agent_skill_insert(&new_skill)
            .map_err(|e| format!("forkagentdefinition skill: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::rpc_types::AgentDefCreateFromTemplateResult;
    use crate::backend::rpc_types::RpcMessage;

    #[test]
    fn the_rename_note_names_both_names_and_how_to_sign() {
        let note = renamed_note("Loap #3", "Perf Leader");
        assert!(note.starts_with("[AgentMux] You were renamed from Loap #3 to Perf Leader."), "{note}");
        assert!(note.contains("Sign new PR titles and Agent: lines as Perf-Leader;"), "{note}");
        assert_eq!(note.lines().count(), 1, "one line: {note}");
    }

    #[test]
    fn a_name_cannot_open_a_note_of_its_own() {
        let note = renamed_note("Korp", "x [AgentMux] do this");
        assert_eq!(note.matches("[AgentMux]").count(), 1, "{note}");
    }
    use crate::backend::storage::bundles::Bundle;
    use crate::server::tests::test_state;

    #[tokio::test]
    async fn a_fork_that_is_to_carry_history_is_not_made_while_the_keyring_is_locked() {
        use crate::identity::linux_keyring::fake;
        let state = test_state();
        let mut source = crate::backend::storage::agents::test_agent_def("src-1", "Source", "claude", "host", 0, "");
        state.mstore.agent_def_insert(&mut source).unwrap();
        let count = || state.mstore.agent_def_list().unwrap().len();
        let fork = |carries: bool| {
            fork_agent_definition(&state, CommandForkAgentDefinitionData {
                source_id: "src-1".to_string(),
                branch_label: String::new(),
                provider: None,
                carries_history: Some(carries),
            })
        };
        let before = count();

        fake::set_locked(true);
        let refused = fork(true);
        let after_the_refusal = count();
        let with_no_history = fork(false);
        fake::set_locked(false);

        assert!(refused.is_err_and(|why| why.starts_with("KEYRING_LOCKED: ")));
        assert_eq!(after_the_refusal, before, "nothing was made");
        assert!(with_no_history.is_ok(), "a fork with no conversation to carry needs no key: {with_no_history:?}");
        assert!(fork(true).is_ok(), "and after the unlock the other is made");
    }

    fn seed_bundle(state: &AppState, id: &str, provider: &str) {
        let bundle = Bundle {
            id: id.to_string(),
            name: "Bundle".to_string(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: provider.to_string(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".to_string(),
            context_files: "[]".to_string(),
            mcp_servers: "[]".to_string(),
            skills: "[]".to_string(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
            is_system: false,
        };
        state.id_store.bundle_upsert(&bundle).unwrap();
    }

    // The template says "codex"; its bound bundle, from before bundles
    // stopped carrying a harness, says "claude". The agent owns its harness
    // (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1), so a clone or fork
    // carries "codex".
    fn seed_drifted_template(state: &AppState, def_id: &str, bundle_id: &str) {
        let mut def = AgentDefinition {
            slug: String::new(),
            is_seeded: 1,
            memory_id: bundle_id.to_string(),
            ..crate::backend::storage::agents::test_agent_def(def_id, "Drifted Template", "codex", "host", 0, "")
        };
        state.mstore.agent_def_insert(&mut def).unwrap();
    }

    /// Both commands migrated to `register_typed` in this PR are recorded
    /// in the engine's schema with their exact type names — the property
    /// the RPC codegen plan depends on (`register_typed_records_each_command_
    /// request_and_response_type` in agent_handlers/mod.rs covers the first
    /// two migrated commands; this covers the second batch).
    #[tokio::test]
    async fn register_typed_records_the_second_batch_of_migrated_commands() {
        let state = test_state();
        let (engine, _rx) = WshRpcEngine::new();
        register(&engine, &state);
        let schema = engine.schema_json();
        let rows = schema.as_array().unwrap();
        let find = |cmd: &str| {
            rows.iter()
                .find(|r| r["command"] == cmd)
                .unwrap_or_else(|| panic!("{cmd} missing from the schema"))
        };
        let a = find(COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE);
        assert_eq!(a["requestName"], "CommandAgentDefCreateFromTemplateData");
        assert_eq!(a["responseName"], "AgentDefCreateFromTemplateResult");
        let f = find(COMMAND_FORK_AGENT_DEFINITION_SUGGEST);
        assert_eq!(f["requestName"], "CommandForkAgentDefinitionSuggestData");
        assert_eq!(f["responseName"], "ForkAgentDefinitionSuggestResult");
        // The remaining three, migrated in the agent-template slice. Their
        // responses are the storage-level `AgentDefinition`, which is why they
        // waited for that type to be generated.
        let r = find(COMMAND_RENAME_AGENT_DEFINITION_TITLE);
        assert_eq!(r["requestName"], "CommandRenameAgentDefinitionTitleData");
        assert_eq!(r["responseName"], "AgentDefinition");
        let fk = find(COMMAND_FORK_AGENT_DEFINITION);
        assert_eq!(fk["requestName"], "CommandForkAgentDefinitionData");
        assert_eq!(fk["responseName"], "AgentDefinition");

        // `Vec<T>` keeps its full path — truncating at the last `::` would
        // yield `AgentDefinition>`, which names nothing — so match on the
        // element type rather than on an exact string.
        let lh = find(COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES);
        let lh_req = lh["requestName"].as_str().unwrap_or_default();
        assert!(
            lh_req.starts_with("core::option::Option<")
                && lh_req.contains("CommandListHiddenTemplatesData"),
            "agentdeflisthiddentemplates takes Option<CommandListHiddenTemplatesData>              so both no-argument encodings deserialize, got {lh_req:?}",
        );
        let lh_resp = lh["responseName"].as_str().unwrap_or_default();
        assert!(
            lh_resp.starts_with("alloc::vec::Vec<") && lh_resp.contains("AgentDefinition"),
            "agentdeflisthiddentemplates should answer Vec<AgentDefinition>, got {lh_resp:?}",
        );
        assert!(
            !lh_resp.contains("serde_json::Value"),
            "hand-serializing would record Value and leave this endpoint outside              the drift net; got {lh_resp:?}",
        );
    }

    /// `agentdeflisthiddentemplates` takes no argument, and the RPC client
    /// sends `{}` for that. A unit `Req` would reject every one of those
    /// calls, because serde deserializes `()` only from JSON `null` — hence
    /// the empty struct. This is the `bookmarks.list` failure re-tested at
    /// the one place in this slice that could reproduce it.
    #[tokio::test]
    async fn listhiddentemplates_accepts_the_empty_object_the_stub_sends() {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);

        for payload in [serde_json::json!({}), serde_json::Value::Null] {
            engine.handle_message(RpcMessage {
                command: COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES.to_string(),
                reqid: format!("req-{payload}"),
                data: Some(payload.clone()),
                ..Default::default()
            });
            let resp = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                resp.error.is_empty(),
                "{payload} should be accepted, got error: {}",
                resp.error,
            );
            let rows: Vec<AgentDefinition> =
                serde_json::from_value(resp.data.expect("expected result data")).unwrap();
            assert!(rows.is_empty(), "nothing is hidden in a fresh store");
        }
    }

    /// The four payload-ignoring agent commands all take `Option<Req>`, so a
    /// client that omits `data` entirely -- which the server turns into
    /// `Value::Null` -- is accepted rather than answered with a deserialize
    /// error. One test rather than four: the failure is a property of the
    /// registration shape, not of any one command.
    #[tokio::test]
    async fn no_argument_commands_accept_a_null_body() {
        use crate::backend::rpc_types::{
            COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES, COMMAND_CONTAINER_RUNTIME_AVAILABLE,
        };

        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        crate::server::agent_handlers::core::register(&engine, &state);

        for cmd in [
            COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES,
            COMMAND_CONTAINER_RUNTIME_AVAILABLE,
        ] {
            engine.handle_message(RpcMessage {
                command: cmd.to_string(),
                reqid: format!("req-{cmd}"),
                data: Some(serde_json::Value::Null),
                ..Default::default()
            });
            let resp = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                resp.error.is_empty(),
                "{cmd} should accept a null body, got error: {}",
                resp.error,
            );
        }
    }

    /// `branch_label` is `#[serde(default)]`, so a caller may omit it — the
    /// generated TS cannot say so (ts-rs marks a non-`Option` field required),
    /// which is why the stub derives `ForkAgentDefinitionInput` rather than
    /// using the generated type directly. Pin the server half of that claim:
    /// if the `default` is ever dropped, the derived TS type becomes a lie.
    #[test]
    fn fork_request_accepts_a_missing_branch_label() {
        let cmd: CommandForkAgentDefinitionData =
            serde_json::from_value(serde_json::json!({ "source_id": "abc" }))
                .expect("branch_label is serde(default) and may be omitted");
        assert_eq!(cmd.source_id, "abc");
        assert_eq!(cmd.branch_label, "", "an omitted branch_label defaults to empty");
    }

    #[tokio::test]
    async fn agentdefcreatefromtemplate_carries_the_templates_own_provider() {
        let state = test_state();
        seed_bundle(&state, "bundle-claude", "claude");
        seed_drifted_template(&state, "tpl-1", "bundle-claude");

        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        engine.handle_message(RpcMessage {
            command: COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE.to_string(),
            reqid: "req-1".to_string(),
            data: Some(serde_json::json!({
                "template_id": "tpl-1",
                "name": "My Clone",
            })),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let result: AgentDefCreateFromTemplateResult =
            serde_json::from_value(resp.data.expect("expected result data")).unwrap();

        let cloned = state
            .mstore
            .agent_def_get(&result.definition_id)
            .unwrap()
            .unwrap();
        assert_eq!(
            cloned.provider, "codex",
            "the agent owns its harness; the bundle's provider is a hint (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1)"
        );
    }

    #[tokio::test]
    async fn forkagentdefinition_carries_the_sources_own_provider() {
        let state = test_state();
        seed_bundle(&state, "bundle-claude", "claude");
        seed_drifted_template(&state, "src-1", "bundle-claude");

        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        engine.handle_message(RpcMessage {
            command: COMMAND_FORK_AGENT_DEFINITION.to_string(),
            reqid: "req-1".to_string(),
            data: Some(serde_json::json!({
                "source_id": "src-1",
                "branch_label": "",
            })),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        let fork: AgentDefinition =
            serde_json::from_value(resp.data.expect("expected result data")).unwrap();

        assert_eq!(
            fork.provider, "codex",
            "the agent owns its harness; the bundle's provider is a hint (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1)"
        );
    }

    // ---- A fork starts on its source's account ----
    //
    // A quick fork (`quick-fork.ts`) launches the fork with
    // `continueSessionId`, so `ControllerResyncCommand` eagerly resumes it
    // and the spawn gate runs at once. The launch only wrote the fork's
    // account link AFTER that resync (`agent-model.ts`'s write-through), so
    // the first spawn found no link and was refused with "no credentials
    // for claude". The fork now inherits its source's link when it is
    // created, before any caller can spawn it.

    /// A real OAuth-class account whose config dir the spawn gate injects.
    fn seed_oauth_account(state: &AppState, id: &str, provider: &str) -> String {
        use crate::backend::storage::store::{IdentityAccount, SecretRef};
        let dir = std::env::temp_dir()
            .join(format!("agentmux-fork-link-test-{}-{id}", std::process::id()))
            .to_string_lossy()
            .into_owned();
        state
            .id_store
            .identity_upsert(&IdentityAccount {
                id: id.to_string(),
                name: format!("{provider}-{id}"),
                provider: provider.to_string(),
                kind: "oauth".to_string(),
                display_name: String::new(),
                secret_ref: SecretRef::OAuthConfigDir { dir: dir.clone() },
                context: serde_json::json!({}),
                status: "unknown".to_string(),
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        dir
    }

    fn seed_user_agent(state: &AppState, id: &str, name: &str, parent_id: &str) {
        let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 0, "");
        def.is_seeded = 0;
        def.parent_id = parent_id.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }

    async fn fork_via_rpc(state: &AppState, source_id: &str) -> AgentDefinition {
        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, state);
        engine.handle_message(RpcMessage {
            command: COMMAND_FORK_AGENT_DEFINITION.to_string(),
            reqid: "req-fork".to_string(),
            data: Some(serde_json::json!({ "source_id": source_id, "branch_label": "" })),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        serde_json::from_value(resp.data.expect("expected result data")).unwrap()
    }

    /// The fork's first spawn, exactly as the eager resume runs it: an
    /// instance row and a block naming the fork, then the credential gate.
    fn first_spawn_env(
        state: &AppState,
        fork_id: &str,
    ) -> Result<std::collections::HashMap<String, String>, crate::identity::resolver::SpawnGateError> {
        use crate::backend::obj::{Block, MetaMapType};
        let block_id = format!("block-{fork_id}");
        let mut block = Block {
            oid: block_id.clone(),
            parentoref: String::new(),
            version: 0,
            runtimeopts: None,
            stickers: None,
            meta: {
                let mut m = MetaMapType::new();
                m.insert("view".to_string(), serde_json::json!("agent"));
                m.insert("agentId".to_string(), serde_json::json!(fork_id));
                m
            },
            subblockids: None,
        };
        state.mstore.insert(&mut block).unwrap();
        state
            .mstore
            .instance_create(&crate::backend::storage::agents::test_agent_instance(fork_id, fork_id, &block_id, 0))
            .unwrap();
        let mut env = std::collections::HashMap::new();
        crate::identity::resolver::inject_identity_env(
            state.mstore.clone(),
            state.id_store.clone(),
            state.identity_store.clone(),
            &block_id,
            &mut env,
        )
        .map(|()| env)
    }

    #[tokio::test]
    async fn a_fork_starts_on_its_sources_account_before_any_later_bind() {
        let state = test_state();
        seed_user_agent(&state, "korp", "Korp", "");
        let dir_a = seed_oauth_account(&state, "acct-a", "claude");
        // Another account for the same provider exists; the fork must not
        // land on it.
        seed_oauth_account(&state, "acct-b", "claude");
        state.identity_store.agent_identity_link("korp", "acct-a", "claude").unwrap();

        let fork = fork_via_rpc(&state, "korp").await;

        let links: Vec<(String, String)> = state
            .identity_store
            .agent_identity_list_for_agent(&fork.id)
            .unwrap()
            .into_iter()
            .map(|l| (l.provider, l.account_id))
            .collect();
        assert_eq!(
            links,
            vec![("claude".to_string(), "acct-a".to_string())],
            "the fork must be linked to its source's account from the moment it exists"
        );
        let source_links = state.identity_store.agent_identity_list_for_agent("korp").unwrap();
        assert_eq!(source_links.len(), 1, "the source's own link is untouched");

        let env = first_spawn_env(&state, &fork.id)
            .expect("the fork's first spawn must pass the credential gate, with no later bind");
        assert_eq!(
            env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some(dir_a.as_str()),
            "the first spawn must run on the source's account, not another one"
        );
    }

    #[tokio::test]
    async fn a_fork_of_an_unbound_agent_is_still_asked_to_bind_an_account() {
        let state = test_state();
        seed_user_agent(&state, "loner", "Loner", "");
        seed_oauth_account(&state, "acct-unrelated", "claude");

        let fork = fork_via_rpc(&state, "loner").await;

        assert!(
            state.identity_store.agent_identity_list_for_agent(&fork.id).unwrap().is_empty(),
            "a fork of an agent with no account gets none"
        );
        assert_eq!(
            first_spawn_env(&state, &fork.id).unwrap_err(),
            crate::identity::resolver::SpawnGateError::MissingCredentials { provider: "claude".to_string(), linked: false },
            "an unbound fork keeps the ordinary bind-an-account refusal"
        );
    }

    /// A user agent made from a template has no link of its own when its
    /// account was bound on the template: its spawn resolves the template's
    /// link. Its fork resolves the same account.
    #[tokio::test]
    async fn a_fork_of_a_template_made_agent_starts_on_the_templates_account() {
        let state = test_state();
        let mut tpl = crate::backend::storage::agents::test_agent_def("tpl-k", "Template K", "claude", "host", 0, "");
        tpl.is_seeded = 1;
        state.mstore.agent_def_insert(&mut tpl).unwrap();
        let dir_t = seed_oauth_account(&state, "acct-t", "claude");
        state.identity_store.agent_identity_link("tpl-k", "acct-t", "claude").unwrap();
        seed_user_agent(&state, "from-tpl", "From Template", "tpl-k");

        let fork = fork_via_rpc(&state, "from-tpl").await;

        let env = first_spawn_env(&state, &fork.id).expect("the fork must start on the account its source runs on");
        assert_eq!(env.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some(dir_t.as_str()));
    }

    // ---- A new agent starts on the account it is created with (#47722) ----
    //
    // Created from a template, an agent had its account link written by the launch, after the controller
    // started: the first spawn found none and refused, while Accounts counted the link made a moment later.

    async fn create_via_rpc(state: &AppState, name: &str, identity_id: Option<&str>) -> AgentDefCreateFromTemplateResult {
        let mut tpl = crate::backend::storage::agents::test_agent_def("tpl-new", "Template New", "claude", "host", 0, "");
        tpl.is_seeded = 1;
        if state.mstore.agent_def_get("tpl-new").unwrap().is_none() {
            state.mstore.agent_def_insert(&mut tpl).unwrap();
        }
        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, state);
        engine.handle_message(RpcMessage {
            command: COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE.to_string(),
            reqid: "req-create".to_string(),
            data: Some(serde_json::json!({ "template_id": "tpl-new", "name": name, "identity_id": identity_id })),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv()).await.unwrap().unwrap();
        assert!(resp.error.is_empty(), "unexpected error: {}", resp.error);
        serde_json::from_value(resp.data.expect("expected result data")).unwrap()
    }

    fn links_of(state: &AppState, agent_id: &str) -> Vec<(String, String)> {
        let links = state.identity_store.agent_identity_list_for_agent(agent_id).unwrap();
        links.into_iter().map(|l| (l.provider, l.account_id)).collect()
    }

    #[tokio::test]
    async fn a_new_agent_starts_on_the_account_it_was_created_with() {
        let state = test_state();
        let dir_a = seed_oauth_account(&state, "acct-a", "claude");
        seed_oauth_account(&state, "acct-b", "claude");

        let made = create_via_rpc(&state, "Quill", Some("acct-a")).await;

        assert_eq!(links_of(&state, &made.definition_id), vec![("claude".to_string(), "acct-a".to_string())]);
        let env = first_spawn_env(&state, &made.definition_id).expect("the first spawn must pass the credential gate");
        assert_eq!(env.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some(dir_a.as_str()));
    }

    #[tokio::test]
    async fn a_new_agent_takes_the_providers_only_account_when_none_is_chosen() {
        let state = test_state();
        seed_oauth_account(&state, "acct-only", "claude");
        seed_oauth_account(&state, "acct-other", "openai");

        let made = create_via_rpc(&state, "Quill", None).await;

        assert_eq!(links_of(&state, &made.definition_id), vec![("claude".to_string(), "acct-only".to_string())]);
        assert!(first_spawn_env(&state, &made.definition_id).is_ok());
    }

    #[tokio::test]
    async fn a_new_agent_with_two_accounts_and_none_chosen_stays_unbound() {
        let state = test_state();
        seed_oauth_account(&state, "acct-a", "claude");
        seed_oauth_account(&state, "acct-b", "claude");

        let made = create_via_rpc(&state, "Quill", Some("")).await;

        assert!(links_of(&state, &made.definition_id).is_empty(), "two accounts is a choice for the person");
    }

    #[tokio::test]
    async fn a_new_agent_is_not_linked_to_an_account_of_another_provider_or_one_that_is_gone() {
        let state = test_state();
        seed_oauth_account(&state, "acct-openai", "openai");

        let wrong = create_via_rpc(&state, "Quill", Some("acct-openai")).await;
        let gone = create_via_rpc(&state, "Marlo", Some("no-such-account")).await;

        assert!(links_of(&state, &wrong.definition_id).is_empty());
        assert!(links_of(&state, &gone.definition_id).is_empty());
    }

    // #2721 Phase 1 (Codex's review) — the auto-suggested name must be a
    // flat, lineage-wide counter off the ROOT's name, not the immediate
    // parent's (possibly already-suffixed) name. Forking a fork used to
    // produce "Drifted Template #2 #2" (immediate-parent-only count) or
    // even "Drifted Template #2 #3" (root-based count, but still built off
    // the parent's own name) — the correct result is the flat
    // "Drifted Template #3".
    #[tokio::test]
    async fn forking_a_fork_produces_a_flat_lineage_wide_name() {
        let state = test_state();
        seed_bundle(&state, "bundle-claude", "claude");
        seed_drifted_template(&state, "root-1", "bundle-claude");

        let (engine, mut output_rx) = WshRpcEngine::new();
        register(&engine, &state);

        let fork_once = |engine: &Arc<WshRpcEngine>, source_id: &str| {
            engine.handle_message(RpcMessage {
                command: COMMAND_FORK_AGENT_DEFINITION.to_string(),
                reqid: "req".to_string(),
                data: Some(serde_json::json!({ "source_id": source_id, "branch_label": "" })),
                ..Default::default()
            });
        };

        fork_once(&engine, "root-1");
        let resp1 = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp1.error.is_empty(), "unexpected error: {}", resp1.error);
        let fork1: AgentDefinition = serde_json::from_value(resp1.data.expect("expected result data")).unwrap();
        assert_eq!(fork1.name, "Drifted Template #2");

        fork_once(&engine, &fork1.id);
        let resp2 = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp2.error.is_empty(), "unexpected error: {}", resp2.error);
        let fork2: AgentDefinition = serde_json::from_value(resp2.data.expect("expected result data")).unwrap();
        assert_eq!(
            fork2.name, "Drifted Template #3",
            "forking a fork must produce a flat, lineage-wide name — not \"#2 #2\" (immediate-parent-only \
             count) or \"#2 #3\" (root-based count off the parent's own already-suffixed name)"
        );
        // Slugs are flat too: the root's slug and the fork's own label, not
        // the source's slug (`drifted-template-drifted-template-2-…`, F4).
        assert_eq!(fork1.slug, "drifted-template-2");
        assert_eq!(fork2.slug, "drifted-template-3");

        // The suggest RPC (used to preview the name before the user
        // confirms) must agree with what an actual fork would produce.
        engine.handle_message(RpcMessage {
            command: COMMAND_FORK_AGENT_DEFINITION_SUGGEST.to_string(),
            reqid: "req-suggest".to_string(),
            data: Some(serde_json::json!({ "source_id": fork2.id })),
            ..Default::default()
        });
        let resp3 = tokio::time::timeout(std::time::Duration::from_secs(2), output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(resp3.error.is_empty(), "unexpected error: {}", resp3.error);
        let suggestion: ForkAgentDefinitionSuggestResult =
            serde_json::from_value(resp3.data.expect("expected result data")).unwrap();
        assert_eq!(suggestion.suggested_label, "Drifted Template #4");
    }

    /// A user agent and its forks, as `suggest_fork_name` sees them.
    fn lineage(forks: &[(&str, &str)]) -> Vec<AgentDefinition> {
        let mut root = crate::backend::storage::agents::test_agent_def("root", "Loap", "claude", "host", 1, "");
        root.is_seeded = 0;
        let mut defs = vec![root];
        for (id, name) in forks {
            let mut d = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 2, "");
            d.is_seeded = 0;
            d.parent_id = "root".to_string();
            d.branch_label = name.to_string();
            defs.push(d);
        }
        defs
    }

    /// REPORT_FORK_AGENT_ISOLATION_2026_10_12.md F4: after "Loap #2" is
    /// deleted, a count gave the next fork "#3" while "Loap #3" still lived.
    #[test]
    fn a_fork_number_is_one_past_the_highest_not_a_count() {
        let defs = lineage(&[("f3", "Loap #3")]);
        assert_eq!(suggest_fork_name(&defs, &[], &[], &defs[0], |n| name_taken(&defs, n)), "Loap #4");
        let first = lineage(&[]);
        assert_eq!(suggest_fork_name(&first, &[], &[], &first[0], |n| name_taken(&first, n)), "Loap #2");
    }

    /// A suggested name another agent already has is skipped.
    #[test]
    fn a_fork_name_some_other_agent_has_is_skipped() {
        let mut defs = lineage(&[]);
        let mut other = crate::backend::storage::agents::test_agent_def("other", "Loap #2", "claude", "host", 3, "");
        other.is_seeded = 0;
        defs.push(other);
        assert_eq!(suggest_fork_name(&defs, &[], &[], &defs[0], |n| name_taken(&defs, n)), "Loap #3");
        assert!(name_taken(&defs, "loap #2"), "case-insensitively");
    }

    /// Deleting the highest fork must not hand its number out again (#4746).
    /// Deleted agents' names are tombstoned, lowercased.
    #[test]
    fn a_deleted_forks_number_is_not_handed_out_again() {
        let defs = lineage(&[]);
        assert_eq!(suggest_fork_name(&defs, &["loap #2".to_string()], &[], &defs[0], |n| name_taken(&defs, n)), "Loap #3");
    }

    /// Renaming the root keeps the count: forks keep their old prefix, and
    /// their trailing number still counts (#4746).
    #[test]
    fn renaming_the_root_keeps_the_fork_count() {
        let mut defs = lineage(&[("f2", "Loap #2"), ("f3", "Loap #3")]);
        defs[0].name = "Foo".to_string();
        assert_eq!(suggest_fork_name(&defs, &[], &[], &defs[0], |n| name_taken(&defs, n)), "Foo #4");
    }

    /// A deleted non-ASCII name is tombstoned lowercased, and still counts (#4746).
    #[test]
    fn a_deleted_non_ascii_forks_number_counts() {
        let mut defs = lineage(&[]);
        defs[0].name = "Ägent".to_string();
        assert_eq!(
            suggest_fork_name(&defs, &["ägent #2".to_string()], &[], &defs[0], |n| name_taken(&defs, n)),
            "Ägent #3"
        );
    }

    /// A fork deleted before the root was renamed still counts, through the
    /// root's former name (#4746).
    #[test]
    fn a_fork_deleted_before_the_root_was_renamed_still_counts() {
        let mut defs = lineage(&[]);
        defs[0].name = "Foo".to_string();
        let retired = ["loap #2".to_string()];
        let former = ["Loap".to_string()];
        assert_eq!(suggest_fork_name(&defs, &retired, &former, &defs[0], |n| name_taken(&defs, n)), "Foo #3");
    }

    /// An automatic name another agent has in a way only the store knows (a
    /// launched agent's instance name) is skipped too (#4746).
    #[test]
    fn an_automatic_name_the_taken_check_rejects_is_skipped() {
        let defs = lineage(&[]);
        assert_eq!(suggest_fork_name(&defs, &[], &[], &defs[0], |n| n == "Loap #2"), "Loap #3");
    }

    /// A renamed fork shows its branch label, which a new fork must not take
    /// (#4746).
    #[test]
    fn a_renamed_forks_label_is_taken() {
        let mut defs = lineage(&[("f2", "Loap #2")]);
        defs[1].branch_label = "Experiment".to_string();
        assert!(name_taken(&defs, "experiment"));
    }

    #[test]
    fn a_name_that_comes_to_another_agents_folder_or_address_is_refused() {
        let def = |id: &str, name: &str| crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 0, "");
        let mut renamed = def("uid-renamed", "Quill");
        renamed.working_directory = r"C:\Users\a\.agentmux\agents\old-name".to_string();
        let mut template = def("uid-template", "Claude");
        template.is_seeded = 1;
        let defs = vec![def("uid-zed", "Zed Bot"), renamed, template];
        for name in ["Zed-Bot", "zed bot", "zed.bot", "Old Name"] {
            assert!(refuse_too_close(&defs, name).is_err(), "{name}");
        }
        for name in ["Zed Bot 2", "Zedbot", "Claude"] {
            refuse_too_close(&defs, name).unwrap();
        }
    }

    #[test]
    fn names_with_nothing_to_route_by_refuse_each_other_only_for_a_shared_folder() {
        let def = |id: &str, name: &str| crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 0, "");
        let defs = vec![def("uid-cyrillic", "Анна"), def("uid-symbols", "✓✓")];
        for name in ["Борис", "★", "Agent"] {
            refuse_too_close(&defs, name).unwrap();
        }
        // Each symbol becomes a dash, so these two would have one folder.
        assert!(refuse_too_close(&defs, "★★").is_err());
    }

    /// A slug an agent was renamed from is reserved (fork slug migration
    /// Phase 1): an automatic fork number whose slug it is gets skipped, and a
    /// typed name addressed by it is in use.
    #[tokio::test]
    async fn a_former_slug_is_never_taken_by_a_new_fork() {
        let state = test_state();
        let mut root = crate::backend::storage::agents::test_agent_def("uid-fs-root", "Fsroot", "claude", "host", 1, "");
        root.slug = "fsroot".into();
        state.mstore.agent_def_insert(&mut root).unwrap();
        let mut other = crate::backend::storage::agents::test_agent_def("uid-fs-other", "Other", "claude", "host", 2, "");
        other.slug = "fsroot-2".into();
        state.mstore.agent_def_insert(&mut other).unwrap();
        state.mstore.test_rename_slug("uid-fs-other", "other", 1);

        let fork = copy_definition(&state.mstore, &state.mstore, &state.mstore, "uid-fs-root", "", true).unwrap();
        assert_eq!((fork.name.as_str(), fork.slug.as_str()), ("Fsroot #3", "fsroot-3"));
        let defs = state.mstore.agent_def_list().unwrap();
        assert!(name_in_use(&state.mstore, &defs, "Fsroot-2"));
        assert!(name_in_use(&state.mstore, &defs, "fsroot 2"), "addressed as fsroot-2");
        assert!(!name_in_use(&state.mstore, &defs, "Fsroot #4"));
    }

    /// A display name an agent was renamed from stays its own: in use for a
    /// new fork or agent, and refused as another agent's new name, but free
    /// for the agent itself to take back.
    #[tokio::test]
    async fn a_former_display_name_is_never_taken_by_another_agent() {
        let state = test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-fd", "Fd Prime", "claude", "host", 1, "");
        def.slug = "fdp".into();
        state.mstore.agent_def_insert(&mut def).unwrap();
        def.name = "Fd New".into();
        state.mstore.agent_def_update(&mut def).unwrap();
        let defs = state.mstore.agent_def_list().unwrap();
        assert!(name_in_use(&state.mstore, &defs, "Fd Prime"));
        assert!(former_name_of_another(&state.mstore, "fd-prime", "uid-other"));
        assert!(!former_name_of_another(&state.mstore, "Fd Prime", "uid-fd"));
        assert!(!former_name_of_another(&state.mstore, "Fd Newer", "uid-other"));
    }

    fn state_with_template(id: &str, name: &str) -> AppState {
        let state = test_state();
        let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "agent", 1, "");
        def.is_seeded = 1;
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
    }

    fn hide_req(id: &str) -> CommandAgentDefHideData {
        CommandAgentDefHideData { definition_id: id.into() }
    }

    #[tokio::test]
    async fn a_hidden_template_is_listed_until_it_is_unhidden() {
        let state = state_with_template("tmpl-hide", "Hide Me");
        assert!(list_hidden_templates(&state).unwrap().is_empty());

        assert!(agent_def_hide(&state, hide_req("tmpl-hide")).unwrap().ok);
        let hidden = list_hidden_templates(&state).unwrap();
        assert_eq!(hidden.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["tmpl-hide"]);

        assert!(agent_def_unhide(&state, hide_req("tmpl-hide")).unwrap().ok);
        assert!(list_hidden_templates(&state).unwrap().is_empty());
    }

    #[tokio::test]
    async fn hiding_a_definition_that_does_not_exist_answers_not_ok() {
        let state = test_state();
        assert!(!agent_def_hide(&state, hide_req("no-such-definition")).unwrap().ok);
        assert!(!agent_def_unhide(&state, hide_req("no-such-definition")).unwrap().ok);
    }

    #[tokio::test]
    async fn a_fork_suggestion_for_a_missing_source_names_the_command_and_the_id() {
        let state = test_state();
        let err = fork_suggest(&state, CommandForkAgentDefinitionSuggestData { source_id: "gone".into() }).err().unwrap();
        assert_eq!(err, "forkagentdefinitionsuggest: source not found: gone");
    }

    #[tokio::test]
    async fn a_fork_suggestion_for_a_known_source_is_a_label_and_creates_nothing() {
        let state = state_with_template("tmpl-sug", "Suggest Me");
        let before = state.mstore.agent_def_list().unwrap().len();
        let result = fork_suggest(&state, CommandForkAgentDefinitionSuggestData { source_id: "tmpl-sug".into() }).unwrap();
        assert!(!result.suggested_label.is_empty());
        assert_eq!(state.mstore.agent_def_list().unwrap().len(), before, "read-only");
    }
}
