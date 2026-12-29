// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Moving an agent to another route or model in place (spec section 7a): what is recorded, and the guard on how
//! often an agent may do it. The harness never changes. Restarting the panes at a turn boundary is the caller's:
//! the choice is read at every spawn, so recording it is what makes the next launch use it.

use super::catalog::{self, Route};
use super::launch::{self, Choice};
use super::token;
use crate::backend::storage::content::AgentContent;
use crate::backend::storage::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The definition content type that holds the [`Previous`].
pub const PREVIOUS_TYPE: &str = "agent:model_route_previous";
/// How many times an agent may change its own model in an hour: each change costs the prompt cache (decision D12).
pub const AGENT_SWITCHES_PER_HOUR: usize = 6;
const HOUR: Duration = Duration::from_secs(3600);

/// What the agent ran on before its last change, for the panel's "Back" row. An empty `route` is the harness's own
/// sign-in, whose model is the agent's runtime setting and not kept here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Previous {
    pub route: String,
    pub model: String,
}

/// The previous route and model of the agent definition `def_id`.
pub fn previous_of(mstore: &Store, def_id: &str) -> Option<Previous> {
    let content = mstore.agent_content_get(def_id, PREVIOUS_TYPE).ok()??;
    serde_json::from_str(&content.content).ok()
}

/// Where a change takes an agent.
#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    /// A model on a route (an empty model is the route's default).
    Route { route: &'a str, model: &'a str },
    /// The harness's own sign-in: no route.
    OwnLogin,
}

/// What a change did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub from: Option<Choice>,
    pub to: Option<Choice>,
}

impl Moved {
    pub fn changed(&self) -> bool {
        self.from != self.to
    }
}

/// Records the agent's move to `target`, after the shared validation and with its old place kept as `previous`.
/// `key_present` says whether a route's key is in the Vault: a route without one is not moved to. Leaving a route
/// keeps its gateway token until the harness is relaunched ([`finish_leaving`]), so a turn in flight finishes.
pub fn move_to(mstore: &Store, def_id: &str, harness: &str, target: Target<'_>, key_present: impl Fn(&Route) -> bool) -> Result<Moved, String> {
    let from = launch::choice_of(mstore, def_id);
    let to = match target {
        Target::OwnLogin => None,
        Target::Route { route, model } => {
            let (route, model) = catalog::validate(harness, route, model)?;
            if !key_present(route) {
                return Err(format!("KEY_MISSING: route {} needs a Vault api-key entry labelled \"{}\", and the Vault has none", route.id, route.key_label));
            }
            Some(Choice { route: route.id.to_string(), model: model.id.to_string() })
        }
    };
    let moved = Moved { from, to };
    // A choice, even of the place the agent is already on.
    super::pending_route::forget(mstore, def_id);
    if !moved.changed() {
        // A saved choice that can't be read is no place to come `from`, yet it refuses the start: the own sign-in takes it off.
        if moved.to.is_none() && launch::saved_choice(mstore, def_id).is_err() {
            mstore.agent_content_delete(def_id, launch::CONTENT_TYPE).map_err(|e| e.to_string())?;
        }
        return Ok(moved);
    }
    remember_previous(mstore, def_id, moved.from.as_ref())?;
    match &moved.to {
        Some(c) => {
            launch::set_choice(mstore, def_id, harness, &c.route, &c.model)?;
        }
        None => {
            mstore.agent_content_delete(def_id, launch::CONTENT_TYPE).map_err(|e| e.to_string())?;
        }
    }
    if let Some(left) = moved.from.as_ref().filter(|f| moved.to.as_ref().is_none_or(|t| t.route != f.route)) {
        mark_leaving(mstore, def_id, left)?;
    }
    // The change stands once the first turn on it has worked ([`super::trial`]).
    super::trial::begin(mstore, def_id, &place_of(moved.from.as_ref()), &place_of(moved.to.as_ref()))?;
    Ok(moved)
}

pub(super) fn place_of(choice: Option<&Choice>) -> Previous {
    choice.map_or(Previous { route: String::new(), model: String::new() }, |c| Previous { route: c.route.clone(), model: c.model.clone() })
}

/// Puts the agent back on `to`, the place it was on before a change whose first turn was refused. The place it is on
/// now becomes `previous`, so the panel can still offer it, and its route is left like any other ([`finish_leaving`]).
pub(super) fn restore(mstore: &Store, def_id: &str, to: &Previous) -> Result<(), String> {
    let failed = launch::choice_of(mstore, def_id);
    // `previous` is written once the old place is back: a restore that fails leaves both as they were.
    if to.route.is_empty() {
        mstore.agent_content_delete(def_id, launch::CONTENT_TYPE).map_err(|e| e.to_string())?;
    } else {
        // The agent's own harness; a definition that can't be read is checked as one the route serves.
        let own = mstore.agent_def_get(def_id).ok().flatten().map(|d| d.provider);
        let route = catalog::route(&to.route).ok_or_else(|| format!("unknown model route {:?}", to.route))?;
        let harness = own.as_deref().filter(|h| route.serves(h)).or_else(|| route.harnesses().first().copied()).unwrap_or_default();
        launch::set_choice(mstore, def_id, harness, &to.route, &to.model)?;
    }
    remember_previous(mstore, def_id, failed.as_ref())?;
    if let Some(left) = failed.as_ref().filter(|f| f.route != to.route) {
        mark_leaving(mstore, def_id, left)?;
    }
    Ok(())
}

/// Adds `left` to the routes being left: an earlier one may still be running the turn.
fn mark_leaving(mstore: &Store, def_id: &str, left: &Choice) -> Result<(), String> {
    let mut all = launch::leaving(mstore, def_id);
    all.retain(|c| c.route != left.route);
    all.push(left.clone());
    let content = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    mstore
        .agent_content_set(&AgentContent { agent_id: def_id.to_string(), content_type: launch::LEAVING_TYPE.to_string(), content, updated_at: agentmux_common::time::now_ms() })
        .map_err(|e| e.to_string())
}

/// Ends the access of every route the agent has left: the harness has been relaunched without it, or nothing is left to
/// relaunch. Until then the gateway keeps answering its token, so a turn in flight is not cut off.
pub fn finish_leaving(mstore: &Store, def_id: &str) {
    let left = launch::leaving(mstore, def_id);
    if left.is_empty() {
        return;
    }
    // A route the agent has since returned to keeps its access.
    let chosen = launch::choice_of(mstore, def_id).map(|c| c.route);
    for l in left.iter().filter(|l| Some(&l.route) != chosen.as_ref()) {
        token::revoke(def_id, &l.route);
    }
    if let Err(e) = mstore.agent_content_delete(def_id, launch::LEAVING_TYPE) {
        tracing::warn!(def_id, error = %e, "model route: the left route's mark was not cleared");
    }
}

fn remember_previous(mstore: &Store, def_id: &str, from: Option<&Choice>) -> Result<(), String> {
    let previous = from.map_or(Previous { route: String::new(), model: String::new() }, |c| Previous { route: c.route.clone(), model: c.model.clone() });
    let content = serde_json::to_string(&previous).map_err(|e| e.to_string())?;
    mstore
        .agent_content_set(&AgentContent { agent_id: def_id.to_string(), content_type: PREVIOUS_TYPE.to_string(), content, updated_at: agentmux_common::time::now_ms() })
        .map_err(|e| e.to_string())
}

/// Whether the pane is in a turn: its harness holds the old route's token until the turn ends.
pub fn pane_in_a_turn(mstore: &Store, block_id: &str) -> bool {
    crate::backend::agent_state::in_turn(mstore, block_id)
}

/// `finish_leaving` for a relaunch of the pane `this_block`, unless another pane of the same agent is still in a turn: its
/// harness holds the old route's token until its own (deferred) relaunch, which is then the one that ends the access.
pub fn finish_leaving_after_relaunch(mstore: &Store, def_id: &str, this_block: &str, in_a_turn: impl Fn(&str) -> bool) {
    use crate::backend::obj::{meta_get_string, Block};
    let busy = mstore
        .get_all::<Block>()
        .unwrap_or_default()
        .iter()
        .any(|b| b.oid != this_block && meta_get_string(&b.meta, "agentId", "") == def_id && in_a_turn(&b.oid));
    if !busy {
        finish_leaving(mstore, def_id);
    }
}

fn switches() -> &'static Mutex<HashMap<String, VecDeque<Instant>>> {
    static SWITCHES: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
    SWITCHES.get_or_init(Default::default)
}

/// Whether an agent may change its own model now: it has made fewer than [`AGENT_SWITCHES_PER_HOUR`] changes in the last
/// hour. Counts nothing; [`count_agent_switch`] is called once the change has been made, so a refused one costs none.
/// A person's change in the panel is not counted at all.
pub fn agent_switch_allowed(agent: &str) -> Result<(), String> {
    check_at(&mut switches().lock().unwrap(), agent, Instant::now())
}

/// Counts one change the agent made to its own model.
pub fn count_agent_switch(agent: &str) {
    switches().lock().unwrap().entry(agent.to_string()).or_default().push_back(Instant::now());
}

fn check_at(all: &mut HashMap<String, VecDeque<Instant>>, agent: &str, now: Instant) -> Result<(), String> {
    let recent = all.entry(agent.to_string()).or_default();
    while recent.front().is_some_and(|t| now.duration_since(*t) >= HOUR) {
        recent.pop_front();
    }
    if recent.len() >= AGENT_SWITCHES_PER_HOUR {
        return Err(format!(
            "an agent may change its model {AGENT_SWITCHES_PER_HOUR} times an hour, because each change makes the new model read the whole conversation again at full price; try again later"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLASH: &str = "deepseek/deepseek-v4.1-flash-1017";
    const PRO: &str = "deepseek/deepseek-v4-pro-0813";

    /// A store holding agents "a1" and "a2": their content is kept on the definition row.
    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        for id in ["a1", "a2"] {
            let mut def = crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 1, "");
            store.agent_def_insert(&mut def).unwrap();
        }
        store
    }

    #[test]
    fn choosing_the_own_sign_in_takes_off_a_saved_route_that_cannot_be_read() {
        let s = store();
        s.agent_content_set(&AgentContent { agent_id: "a1".into(), content_type: launch::CONTENT_TYPE.into(), content: "{not json".into(), updated_at: 1 }).unwrap();
        assert!(launch::saved_choice(&s, "a1").is_err());
        move_to(&s, "a1", "claude", Target::OwnLogin, |_| true).unwrap();
        assert_eq!(launch::saved_choice(&s, "a1"), Ok(None));
    }

    /// Choosing the harness's own sign-in is a choice too, even for an agent already on it: a route it was waiting to take
    /// after a move is not put over it when the key is added later.
    #[test]
    fn choosing_the_own_sign_in_drops_a_route_the_agent_was_waiting_for() {
        use super::super::pending_route::{self, Pending, Settled};
        let s = store();
        let waiting = Pending { harness: "claude".into(), route: "openrouter".into(), model: PRO.into(), key_label: "OpenRouter API key".into() };
        pending_route::set_pending(&s, "a1", &waiting).unwrap();
        move_to(&s, "a1", "claude", Target::OwnLogin, |_| true).unwrap();
        assert_eq!(pending_route::settle(&s, "a1", |_| true), Settled::Nothing);
        assert!(launch::choice_of(&s, "a1").is_none());
    }

    #[test]
    fn a_move_keeps_where_the_agent_was_and_a_move_back_returns_to_it() {
        let s = store();
        let on = |model| Target::Route { route: "openrouter", model };
        let first = move_to(&s, "a1", "claude", on(FLASH), |_| true).unwrap();
        assert_eq!((first.from, first.to.unwrap().model), (None, FLASH.to_string()));
        assert_eq!(previous_of(&s, "a1"), Some(Previous { route: String::new(), model: String::new() }));
        let second = move_to(&s, "a1", "claude", on(PRO), |_| true).unwrap();
        assert!(second.changed());
        assert_eq!(previous_of(&s, "a1"), Some(Previous { route: "openrouter".into(), model: FLASH.into() }));
        assert_eq!(launch::choice_of(&s, "a1").unwrap().model, PRO);
        let left = move_to(&s, "a1", "claude", Target::OwnLogin, |_| true).unwrap();
        assert_eq!(left.to, None);
        let left_now: Vec<_> = launch::leaving(&s, "a1").into_iter().map(|c| (c.route, c.model)).collect();
        assert_eq!(left_now, [("openrouter".to_string(), PRO.to_string())], "a turn in flight keeps its token and model until the relaunch");
        finish_leaving(&s, "a1");
        assert!(launch::leaving(&s, "a1").is_empty());
        assert!(launch::choice_of(&s, "a1").is_none());
        assert_eq!(previous_of(&s, "a1").unwrap().model, PRO);
    }

    #[test]
    fn a_second_change_within_a_turn_keeps_the_first_route_until_the_relaunch() {
        let s = store();
        let openrouter = catalog::route("openrouter").unwrap();
        move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: FLASH }, |_| true).unwrap();
        move_to(&s, "a1", "claude", Target::Route { route: super::super::bedrock::ROUTE_ID, model: "" }, |_| true).unwrap();
        move_to(&s, "a1", "claude", Target::OwnLogin, |_| true).unwrap();

        assert_eq!(launch::model_on_route(&s, "a1", openrouter).map(|m| m.id), Some(FLASH), "the turn still runs on it");
        finish_leaving(&s, "a1");
        assert!(launch::model_on_route(&s, "a1", openrouter).is_none());
        assert!(launch::leaving(&s, "a1").is_empty());
    }

    #[test]
    fn staying_where_it_is_changes_nothing_and_forgets_nothing() {
        let s = store();
        move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: FLASH }, |_| true).unwrap();
        move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: PRO }, |_| true).unwrap();
        let again = move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: PRO }, |_| true).unwrap();
        assert!(!again.changed());
        assert_eq!(previous_of(&s, "a1").unwrap().model, FLASH, "a no-op is not a change of place");
        assert!(!move_to(&s, "a2", "claude", Target::OwnLogin, |_| true).unwrap().changed());
        assert!(previous_of(&s, "a2").is_none());
    }

    #[test]
    fn a_route_without_its_key_or_the_wrong_harness_is_not_moved_to() {
        let s = store();
        let e = move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: "" }, |_| false).unwrap_err();
        assert!(e.starts_with("KEY_MISSING") && e.contains("OpenRouter API key"), "{e}");
        assert!(move_to(&s, "a1", "gemini", Target::Route { route: "openrouter", model: "" }, |_| true).is_err());
        assert!(launch::choice_of(&s, "a1").is_none() && previous_of(&s, "a1").is_none(), "a refused move leaves no trace");
    }

    #[test]
    fn the_left_route_ends_only_when_no_other_pane_of_the_agent_is_still_in_a_turn() {
        use crate::backend::obj::{Block, MetaMapType};
        let s = store();
        for oid in ["5b1a3c52-7d0e-4d43-9a43-2f6a0f4f3c21", "5b1a3c52-7d0e-4d43-9a43-2f6a0f4f3c22"] {
            let mut meta = MetaMapType::new();
            meta.insert("agentId".to_string(), serde_json::json!("a1"));
            let mut block = Block { oid: oid.to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
            s.insert(&mut block).unwrap();
        }
        let (idle, busy) = ("5b1a3c52-7d0e-4d43-9a43-2f6a0f4f3c21", "5b1a3c52-7d0e-4d43-9a43-2f6a0f4f3c22");
        move_to(&s, "a1", "claude", Target::Route { route: "openrouter", model: FLASH }, |_| true).unwrap();
        move_to(&s, "a1", "claude", Target::OwnLogin, |_| true).unwrap();
        finish_leaving_after_relaunch(&s, "a1", idle, |b| b == busy);
        assert!(!launch::leaving(&s, "a1").is_empty(), "the idle pane's relaunch leaves the busy pane its token");
        finish_leaving_after_relaunch(&s, "a1", busy, |b| b == busy);
        assert!(launch::leaving(&s, "a1").is_empty(), "the busy pane's own relaunch ends it");
    }

    #[test]
    fn an_agent_may_switch_six_times_an_hour_and_then_waits_and_a_refused_change_costs_nothing() {
        let mut all = HashMap::new();
        let start = Instant::now();
        for i in 0..AGENT_SWITCHES_PER_HOUR {
            let at = start + Duration::from_secs(i as u64);
            check_at(&mut all, "x", at).unwrap();
            all.get_mut("x").unwrap().push_back(at);
        }
        let refused = check_at(&mut all, "x", start + Duration::from_secs(60)).unwrap_err();
        assert!(refused.contains("6 times an hour"), "{refused}");
        assert_eq!(all["x"].len(), AGENT_SWITCHES_PER_HOUR, "checking counts nothing");
        check_at(&mut all, "y", start + Duration::from_secs(60)).unwrap();
        check_at(&mut all, "x", start + HOUR + Duration::from_secs(1)).unwrap();
    }
}
