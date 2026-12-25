// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A move arriving over the LAN, as `Agents import` places a file (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 6.4,
//! step D of the build). The archive was received as sealed chunks and opened into one file; before anything is made it is
//! checked against what the source **signed** in its offer: the manifest must hash to the offered hash, be signed by the
//! source's own install key, and name the agent the offer named. The agent is then placed as a move: it keeps its id and
//! arrives stopped, with its memory and history.
//!
//! The person's decision was taken before the first chunk (`remote_ops::move_consent`), so this asks no one again.

use std::path::Path;

use super::{apply, load, make_plan, Mode};
use crate::backend::agent_archive::SignatureState;
use super::AppState;

/// What the signed offer says the archive is.
pub(crate) struct Expect<'a> {
    pub manifest_hash: &'a str,
    /// The source install's public key: the archive must be signed by it.
    pub source_public: [u8; 32],
    pub uid: &'a str,
    pub name: &'a str,
    /// The route the signed offer names, when it does.
    pub route: Option<&'a crate::backend::agent_move::signed::RouteRef>,
    /// What the person was shown about it when the offer was filed (`RouteCall::shown`): the route is kept only when it still
    /// comes to the same, so a key added after the person decided does not start billing they were not told about.
    pub route_shown: &'a str,
}

/// What a paid route the offer names comes to on this computer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RouteCall {
    /// The offer names none.
    None,
    /// It is kept: the catalog has it and its key is in this computer's Vault. The sentence says who pays.
    Keep(String),
    /// It is not kept, and why: the agent uses its harness's own sign-in until a route is chosen here.
    Drop(String),
}

impl RouteCall {
    /// The words the person was shown, empty when there was nothing to show.
    pub(crate) fn shown(&self) -> String {
        match self {
            RouteCall::None => String::new(),
            RouteCall::Keep(text) | RouteCall::Drop(text) => text.clone(),
        }
    }
}

/// The Vault key a route the offer names needs and this computer does not have: its label, when the catalog has the route and
/// only the key is missing (a route the catalog does not know has nothing to ask for).
pub(crate) fn missing_key(state: &AppState, named: Option<&crate::backend::agent_move::signed::RouteRef>) -> Option<&'static str> {
    let r = named?;
    let (route, _) = crate::backend::model_gateway::catalog::validate(&r.harness, &r.route, &r.model).ok()?;
    (!crate::backend::vault::route_key::present(&state.identity_store, route.key_label)).then_some(route.key_label)
}

/// Judges the route a signed offer names, for the person's decision and for the registration: the same answer in both.
pub(crate) fn route_call(state: &AppState, named: Option<&crate::backend::agent_move::signed::RouteRef>) -> RouteCall {
    use crate::backend::model_gateway::{ask, catalog};
    let Some(r) = named else { return RouteCall::None };
    match catalog::validate(&r.harness, &r.route, &r.model) {
        Err(e) => RouteCall::Drop(format!("its route {}/{} is not available here ({e}): it uses its harness's own sign-in until a route is chosen", r.route, r.model)),
        Ok((route, model)) => {
            if !crate::backend::vault::route_key::present(&state.identity_store, route.key_label) {
                // The route is taken as soon as the key is there (`pending_route::settle`), so this names who then pays.
                let pays = ask::consent_line(&ask::Picked { route, model, harness: r.harness.clone() });
                return RouteCall::Drop(format!(
                    "its route {} needs the \"{}\" key in the Vault, which this computer does not have: it uses its harness's own sign-in until the key is added, then takes the route by itself.{}",
                    route.label, route.key_label, pays.trim_end_matches('.')
                ));
            }
            RouteCall::Keep(ask::consent_line(&ask::Picked { route, model, harness: r.harness.clone() }).trim().to_string())
        }
    }
}

/// Why an archive is not placed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// The archive is not what was offered: the move is over.
    NotWhatWasOffered(String),
    /// It cannot be placed now (a name or an id here is taken): the move stays staged until it is decided.
    Blocked(String),
}

/// The archive, read and planned, not yet placed.
pub(crate) struct Verified {
    loaded: super::Loaded,
    plan: super::Plan,
    /// The route the offer named whose key this computer does not have: kept so the agent takes it when the key lands, and the person
    /// gets the Vault request for the key once the agent is here.
    needs_key: Option<crate::backend::model_gateway::pending_route::Pending>,
}

/// What was made.
pub(crate) struct Placed {
    pub uid: String,
    pub name: String,
    pub slug: String,
    pub warnings: Vec<String>,
    /// The Vault key its route needs that is not here (see [`Verified`]): the label.
    pub needs_key: Option<String>,
}

/// Reads the archive at `path` (every part against its manifest) and checks it against the signed offer.
pub(crate) fn verify(state: &AppState, path: &Path, expect: &Expect<'_>, at: &super::Where) -> Result<Verified, Why> {
    let bad = |m: String| Why::NotWhatWasOffered(m);
    let loaded = load(path).map_err(|e| bad(e.message))?;
    if crate::backend::memory::record::sha256_hex(&loaded.manifest.signed_bytes()) != expect.manifest_hash {
        return Err(bad("the archive is not the one that was offered: its manifest does not hash to the offered hash".to_string()));
    }
    match &loaded.signature {
        SignatureState::Valid { public_key } if *public_key == expect.source_public => {}
        _ => return Err(bad("the archive is not signed by the computer that sent it".to_string())),
    }
    if loaded.manifest.agent.uid != expect.uid || loaded.manifest.agent.name != expect.name {
        return Err(bad("the archive is of another agent than the one offered".to_string()));
    }
    let plan = make_plan(state, &loaded, Mode::Move, None, at).map_err(|e| bad(e.message))?;
    if plan.uid != expect.uid || plan.name != expect.name {
        return Err(bad("the definition in the archive is of another agent than the one offered".to_string()));
    }
    // Signed by the key the source's certificate names, and the person decided on its offer: not an unknown computer, whatever pins are here.
    let mut plan = plan;
    if !plan.origin.verified() {
        plan.origin = super::Origin::Pinned { computer: super::one_line(&loaded.manifest.source.host_hint, 40), how: super::origin::Pin::Offer };
    }
    if !plan.blockers.is_empty() {
        return Err(Why::Blocked(plan.blockers.join("; ")));
    }
    // A paid model route is kept only when the person was shown it (the signed offer names it, and the consent said who pays),
    // the archive names exactly that route, and this computer has it and its key. Any other route is not installed: the agent
    // arrives on its harness's own sign-in and a route is chosen here.
    let mut needs_key = None;
    if let Some(r) = plan.definition.route.take() {
        let named_by_offer = expect.route.is_some_and(|n| n.harness == plan.definition.harness && n.route == r.route && n.model == r.model);
        match (named_by_offer, route_call(state, expect.route)) {
            (true, RouteCall::Keep(now)) if now == expect.route_shown => plan.definition.route = Some(r),
            (true, RouteCall::Keep(_)) => {
                plan.warnings.push(format!("its route {}/{} was not set: what it would bill was not what the person was shown when they decided, so the agent uses its harness's own sign-in until a route is chosen here", r.route, r.model));
                plan.route_line.clear();
            }
            (true, RouteCall::Drop(why)) => {
                needs_key = missing_key(state, expect.route).zip(expect.route).map(|(key_label, n)| crate::backend::model_gateway::pending_route::Pending {
                    harness: n.harness.clone(),
                    route: n.route.clone(),
                    model: n.model.clone(),
                    key_label: key_label.to_string(),
                });
                plan.warnings.push(why);
                plan.route_line.clear();
            }
            _ => {
                plan.warnings.push(format!("its route {}/{} was not set: the offer the person decided on did not name it, so the agent uses its harness's own sign-in until a route is chosen here", r.route, r.model));
                plan.route_line.clear();
            }
        }
    }
    Ok(Verified { loaded, plan, needs_key })
}

/// Makes the agent from the verified archive: its conversation, its memory, then the definition, last.
pub(crate) fn place(state: &AppState, path: &Path, verified: Verified) -> Result<Placed, String> {
    let waiting = verified.needs_key;
    let (_, plan, mut extra) = apply(state, path, &verified.loaded, verified.plan, "Agents move").map_err(|e| e.message)?;
    // The route it came with waits for its key, and is taken when the key lands (`pending_route::settle`).
    let mut needs_key = None;
    if let Some(pending) = waiting {
        match crate::backend::model_gateway::pending_route::set_pending(&state.mstore, &plan.uid, &pending) {
            Ok(()) => needs_key = Some(pending.key_label),
            Err(e) => extra.warnings.push(format!("its route could not be kept to take once its key is added: {e}")),
        }
    }
    // What was left out is said, never reported as an unqualified success.
    let mut warnings = plan.warnings.clone();
    warnings.extend(extra.memory_skipped.drain(..).map(|m| format!("memory not placed: {m}")));
    warnings.append(&mut extra.warnings);
    Ok(Placed { uid: plan.uid, name: plan.name, slug: extra.slug, warnings, needs_key })
}

/// A commit that was interrupted after it placed a conversation and before the agent was made leaves conversations of this
/// agent that the plan would refuse (it never places over a conversation). The archive's conversations are taken back so the
/// placement can run again; none existed before the first check of this move, which refused otherwise.
pub(crate) fn undo_partial(state: &AppState, path: &Path) {
    let (Ok(loaded), Some(gfs)) = (load(path), state.global_transcript_store.as_deref()) else { return };
    for part in &loaded.manifest.parts {
        if let Some(zone) = crate::backend::agent_archive::place::session_zone(&loaded.manifest.agent.uid, &part.path) {
            crate::backend::agent_archive::place::remove_session(gfs, &zone);
        }
    }
}
