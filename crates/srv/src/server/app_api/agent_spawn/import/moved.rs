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
}

/// What was made.
pub(crate) struct Placed {
    pub uid: String,
    pub name: String,
    pub slug: String,
    pub warnings: Vec<String>,
}

/// Reads the archive at `path` (every part against its manifest) and checks it against the signed offer.
pub(crate) fn verify(state: &AppState, path: &Path, expect: &Expect<'_>) -> Result<Verified, Why> {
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
    let plan = make_plan(state, &loaded, Mode::Move, None).map_err(|e| bad(e.message))?;
    if plan.uid != expect.uid || plan.name != expect.name {
        return Err(bad("the definition in the archive is of another agent than the one offered".to_string()));
    }
    if !plan.blockers.is_empty() {
        return Err(Why::Blocked(plan.blockers.join("; ")));
    }
    // A paid model route the archive names is not installed by a move: the person who allowed it was shown the agent, not
    // the billing behind a route, so the agent arrives on its harness's own sign-in and a route is chosen here.
    let mut plan = plan;
    if let Some(r) = plan.definition.route.take() {
        plan.warnings.push(format!("its route {}/{} was not set: a route is chosen on this computer, so the agent uses its harness's own sign-in until then", r.route, r.model));
        plan.route_line.clear();
    }
    Ok(Verified { loaded, plan })
}

/// Makes the agent from the verified archive: its conversation, its memory, then the definition, last.
pub(crate) fn place(state: &AppState, path: &Path, verified: Verified) -> Result<Placed, String> {
    let (_, plan, mut extra) = apply(state, path, &verified.loaded, verified.plan).map_err(|e| e.message)?;
    // What was left out is said, never reported as an unqualified success.
    let mut warnings = plan.warnings.clone();
    warnings.extend(extra.memory_skipped.drain(..).map(|m| format!("memory not placed: {m}")));
    warnings.append(&mut extra.warnings);
    Ok(Placed { uid: plan.uid, name: plan.name, slug: extra.slug, warnings })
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
