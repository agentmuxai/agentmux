// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which cookie jar a browser tab browses as: its block's `browser:identity`
//! (docs/specs/SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §5–§6). Absent
//! for Personal; `incognito:<jar>` for an in-memory jar of its own, which the
//! CEF host makes on first use. Set when the tab is opened and never changed:
//! to browse as someone else, open another tab.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::backend::browser_profiles_store::BrowserProfile;
use crate::backend::obj::{Block, MetaMapType};
use crate::server::AppState;

pub(crate) const IDENTITY_META_KEY: &str = "browser:identity";

/// Most Incognito jars open at once: each is its own Chrome profile with its
/// own renderer (identities spec §4.3). The host keeps the same cap.
pub(crate) const MAX_INCOGNITO_JARS: usize = 8;

/// Is `identity` a well-formed Incognito identity?
pub(crate) fn is_incognito(identity: &str) -> bool {
    identity
        .strip_prefix("incognito:")
        .is_some_and(|jar| (8..=64).contains(&jar.len()) && jar.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
}

/// The profile id of a `profile:<id>` identity.
pub(crate) fn profile_id(identity: &str) -> Option<&str> {
    identity
        .strip_prefix("profile:")
        .filter(|id| crate::backend::browser_profiles_store::is_profile_id(id))
}

/// The ids of the named profiles there are, or `None` when they can't be read.
pub(crate) fn profile_ids() -> Option<HashSet<String>> {
    ids_of(crate::server::app_api::browser_profiles_list())
}

/// The ids in a read of the profiles, `None` for a read that failed.
pub(crate) fn ids_of(read: Result<Vec<BrowserProfile>, String>) -> Option<HashSet<String>> {
    match read {
        Ok(ps) => Some(ps.into_iter().map(|p| p.id).collect()),
        Err(e) => {
            tracing::warn!(error = %e, "[browser-identity] couldn't read the browser profiles");
            None
        }
    }
}

fn identity_of(meta: &MetaMapType) -> Option<&str> {
    meta.get(IDENTITY_META_KEY).and_then(Value::as_str)
}

/// Whether the pane with `meta` browses in an Incognito jar.
pub(crate) fn browses_incognito(meta: &MetaMapType) -> bool {
    identity_of(meta).is_some_and(is_incognito)
}

/// Whether a pane with `meta` browses apart from the person's own sign-ins: in an Incognito jar, or as a profile that is an
/// agent's own. Only these two are let in: Personal, a profile of the person's that agents may use, and an identity or a
/// profile that isn't known all answer no. `profiles` is the list as it was read.
pub(crate) fn browses_apart_from_the_person(meta: &MetaMapType, profiles: Result<Vec<BrowserProfile>, String>) -> bool {
    let Some(identity) = identity_of(meta) else { return false };
    if is_incognito(identity) {
        return true;
    }
    let (Some(id), Ok(profiles)) = (profile_id(identity), profiles) else { return false };
    profiles.iter().any(|p| p.id == id && p.owner_agent.is_some())
}

/// Whether pane `block_id` is an Incognito one. A pane srv no longer has can't be told apart, so it counts as one.
pub(crate) fn is_incognito_pane(state: &AppState, block_id: &str) -> bool {
    match state.mstore.get::<Block>(block_id) {
        Ok(Some(block)) => browses_incognito(&block.meta),
        _ => true,
    }
}

/// What a log may hold of an address, or a site, that the pane `block_id` is at or asks for: scheme and host, and for an
/// Incognito pane nothing of it.
pub(crate) fn address_for_log(state: &AppState, block_id: &str, url: &str) -> String {
    agentmux_common::log_address::log_address(url, is_incognito_pane(state, block_id))
}

/// Whose sign-ins a pane with `meta` browses with, in words: "personal" (no identity), "incognito" (a jar of
/// its own) or the named profile. What `OpenBrowser` tells the agent that opened it.
pub(crate) fn browsing_as(meta: &MetaMapType) -> String {
    match identity_of(meta) {
        None => "personal".to_string(),
        Some(i) if is_incognito(i) => "incognito".to_string(),
        Some(i) => profile_id(i)
            .and_then(|id| crate::server::app_api::browser_profiles_list().ok()?.into_iter().find(|p| p.id == id))
            .map_or_else(|| i.to_string(), |p| format!("profile:{}", p.name)),
    }
}

/// The Incognito identities blocks use now: the jars the host must keep.
/// `None` when the store can't be read: the host then keeps every jar, rather
/// than taking an empty list as "no tab uses any" and signing them all out.
pub(crate) fn live_jars(state: &AppState) -> Option<Vec<String>> {
    let blocks = match state.mstore.get_all::<Block>() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "[browser-identity] couldn't list blocks; the host keeps its jars");
            return None;
        }
    };
    let set: HashSet<String> = blocks
        .iter()
        .filter_map(|b| identity_of(&b.meta))
        .filter(|i| is_incognito(i))
        .map(str::to_string)
        .collect();
    Some(set.into_iter().collect())
}

/// Whether a tab may name profile `id`, given the profiles there are (`None` when they can't be read).
fn check_profile(id: &str, known: Option<HashSet<String>>) -> Result<(), String> {
    let known = known.ok_or("couldn't read the browser profiles")?;
    if known.contains(id) {
        Ok(())
    } else {
        Err(format!("there is no browser profile {id:?}"))
    }
}

/// Check the identity a client gives a new browser tab (`pane.open`): an
/// Incognito one that is well formed, within the cap unless it shares a jar
/// already open. Anything else
/// fails the open rather than quietly browsing in the shared jar.
pub(crate) fn check_new_tab(state: &AppState, meta: &MetaMapType) -> Result<(), String> {
    let Some(v) = meta.get(IDENTITY_META_KEY) else { return Ok(()) };
    let identity = v.as_str().unwrap_or("");
    if let Some(id) = profile_id(identity) {
        return check_profile(id, profile_ids());
    }
    if !is_incognito(identity) {
        return Err(format!("{IDENTITY_META_KEY} must be incognito:<id> or profile:<id>"));
    }
    let open = live_jars(state).ok_or("couldn't count the Incognito tabs open")?;
    if !open.iter().any(|j| j == identity) && open.len() >= MAX_INCOGNITO_JARS {
        return Err(format!(
            "at most {MAX_INCOGNITO_JARS} Incognito tabs can be open at once: close one to open another"
        ));
    }
    Ok(())
}

/// A popup pane browses as the tab that opened it: same jar, so a sign-in in
/// it signs in the tab.
pub(crate) fn inherit(meta: &mut MetaMapType, opener: &Block) {
    if let Some(identity) = identity_of(&opener.meta).filter(|i| is_incognito(i) || profile_id(i).is_some()) {
        meta.insert(IDENTITY_META_KEY.to_string(), json!(identity));
    }
}

/// How many more Incognito jars a layout replay may open: the cap less those
/// open now (none when they can't be counted).
pub(crate) fn jars_available(state: &AppState) -> usize {
    live_jars(state).map_or(0, |open| MAX_INCOGNITO_JARS.saturating_sub(open.len()))
}

/// For a layout being replayed: each Incognito identity becomes a fresh one,
/// so the replay doesn't share a jar with a tab still open. Tabs that shared
/// a jar keep sharing one. `fresh` maps old to new across the replay; at most
/// `available` fresh jars are made. Returns false for a tab that would need
/// one more: it is left out of the replay, not opened as a blank pane or in
/// the shared jar.
pub(crate) fn refresh_for_replay(
    meta: &mut Value,
    fresh: &mut HashMap<String, String>,
    available: usize,
    profiles: Option<&HashSet<String>>,
) -> bool {
    let Some(obj) = meta.as_object_mut() else { return true };
    // A tab of a profile that no longer exists is left out, not reopened in
    // a jar the host would make anew under the old id.
    if let Some(id) = obj.get(IDENTITY_META_KEY).and_then(Value::as_str).and_then(profile_id) {
        return profiles.is_some_and(|known| known.contains(id));
    }
    let Some(old) = obj.get(IDENTITY_META_KEY).and_then(Value::as_str).filter(|i| is_incognito(i)).map(str::to_string) else {
        return true;
    };
    if !fresh.contains_key(&old) && fresh.len() >= available {
        tracing::info!("[browser-identity] a replayed Incognito tab left out: no jar to spare");
        return false;
    }
    let new = fresh.entry(old).or_insert_with(|| format!("incognito:{}", uuid::Uuid::new_v4())).clone();
    obj.insert(IDENTITY_META_KEY.to_string(), json!(new));
    true
}

/// Who owns an agent's own browser profile: its uid, which a rename keeps, else (an agent srv does not know by
/// a uid) the name it calls itself.
pub(crate) fn profile_owner(state: &AppState, agent: &str) -> String {
    state.reactive_handler.get_agent(agent).and_then(|a| a.uid).unwrap_or_else(|| agent.to_string())
}

/// May the agent `owner` (see [`profile_owner`]) browse as `p`: its own profile, or one the user lets agents use.
fn agent_may_use(p: &BrowserProfile, owner: &str) -> bool {
    p.agents_allowed || p.owner_agent.as_deref() == Some(owner)
}

/// The identity an agent's `OpenBrowser` asked for by `profile` browses as:
/// its own profile for nothing, "" or "own" (made by srv before this, see
/// `app_api::browser_profiles::ensure_agent_profile`); none (Personal) for
/// "personal"; a fresh Incognito jar for "incognito", always allowed since it gives
/// the agent less, not more; and a named profile (by name, any case, or id): the
/// agent's own, or one the user switched on "Agents may use it" for in Settings →
/// Browser (docs/specs/SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04.md).
pub(crate) fn identity_for_agent(owner: &str, requested: &str, profiles: &[BrowserProfile]) -> Result<Option<String>, String> {
    let requested = requested.trim();
    if requested.eq_ignore_ascii_case("personal") {
        return Ok(None);
    }
    if requested.eq_ignore_ascii_case("incognito") {
        return Ok(Some(format!("incognito:{}", uuid::Uuid::new_v4())));
    }
    if requested.is_empty() || requested.eq_ignore_ascii_case("own") {
        return match profiles.iter().find(|p| p.owner_agent.as_deref() == Some(owner)) {
            Some(p) => Ok(Some(format!("profile:{}", p.id))),
            None => Err("your own browser profile couldn't be made (the browser profiles can't be read or written); ask for \"incognito\" meanwhile".to_string()),
        };
    }
    let allowed = || {
        let names: Vec<&str> = profiles.iter().filter(|p| agent_may_use(p, owner)).map(|p| p.name.as_str()).collect();
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    };
    // The agent's own profile first, then the user's, then another agent's.
    let named = |p: &&BrowserProfile| p.name.eq_ignore_ascii_case(requested) || p.id == requested;
    let found = profiles.iter().filter(named).min_by_key(|p| match p.owner_agent.as_deref() {
        Some(o) if o == owner => 0,
        None => 1,
        Some(_) => 2,
    });
    let Some(p) = found else {
        return Err(format!(
            "there is no browser profile called {requested:?}. Use \"incognito\", or a profile you may use: {}",
            allowed()
        ));
    };
    if !agent_may_use(p, owner) {
        return Err(format!(
            "the user hasn't let agents use the browser profile {:?}: they can switch on \"Agents may use it\" for it in Settings → Browser. Use \"incognito\", or a profile agents may use: {}",
            p.name,
            allowed()
        ));
    }
    Ok(Some(format!("profile:{}", p.id)))
}

/// What a container agent's `profile` asks for, once its defaults are applied. A container agent exists
/// to be isolated from the user's own sign-ins, so with nothing asked it gets its own profile, never
/// Personal; it browses as another named profile only when the user lets agents use that profile
/// (the check `identity_for_agent` makes for every agent).
fn requested_by_container(requested: Option<&str>) -> Result<&str, String> {
    match requested.map(str::trim) {
        None | Some("") => Ok("own"),
        Some(r) if r.eq_ignore_ascii_case("personal") => Err(
            "a container agent doesn't browse as the user's Personal profile: it has its own profile by default, or a profile the user \
             lets agents use (Settings → Browser → \"Agents may use it\")"
                .to_string(),
        ),
        Some(r) => Ok(r),
    }
}

/// Whether `requested` (an `OpenBrowser` `profile`) asks for the agent's own profile, which srv makes the first time.
pub(crate) fn asks_for_own(agent_id: &str, requested: Option<&str>) -> bool {
    match requested.map(str::trim) {
        None | Some("") => true,
        Some(r) => r.eq_ignore_ascii_case("own") || r.eq_ignore_ascii_case(agent_id),
    }
}

/// The `profile` an agent's open is carried out with. With none asked for, the agent browses as its own: made here,
/// the first time. If it can't be made (the shared folder is given up to an older srv), a fresh Incognito jar, never
/// the user's Personal.
pub(crate) async fn requested_or_own(state: &AppState, agent_id: &str, requested: Option<&str>) -> Option<String> {
    if asks_for_own(agent_id, requested) {
        let owner = profile_owner(state, agent_id);
        if let Err(e) = crate::server::app_api::browser_ensure_agent_profile(state, &owner, agent_id).await {
            tracing::warn!(agent_id = %agent_id, error = %e, "[ui-automation] browser open: no own profile; Incognito instead");
            return Some("incognito".to_string());
        }
    }
    requested.map(str::to_string)
}

/// `OpenBrowser`'s `profile`: give the agent's new tab the identity it asked
/// for, checked like any new tab (the platform, the Incognito cap). With nothing asked, every agent, native
/// or container, browses as its own profile ([`requested_by_container`] for the container's other rules).
pub(crate) fn for_agent_open(state: &AppState, meta: &mut MetaMapType, owner: &str, requested: Option<&str>, from_container: bool) -> Result<(), String> {
    let requested = if from_container { requested_by_container(requested)? } else { requested.unwrap_or("own") };
    // An Incognito or Personal tab needs no list of profiles; a named one, or the agent's own, can't be had without it.
    let listless = ["incognito", "personal"].iter().any(|r| requested.trim().eq_ignore_ascii_case(r));
    let profiles = match crate::server::app_api::browser_profiles_list() {
        Ok(profiles) => profiles,
        Err(_) if listless => Vec::new(),
        Err(e) => return Err(e),
    };
    if let Some(identity) = identity_for_agent(owner, requested, &profiles)? {
        meta.insert(IDENTITY_META_KEY.to_string(), json!(identity));
        check_new_tab(state, meta)?;
    }
    Ok(())
}

/// Whether pane `block_id` is a container agent's: whatever key it asks with, what it opens is not the user's own.
pub(crate) fn in_container(state: &AppState, block_id: &str) -> bool {
    state.mstore.get::<Block>(block_id).ok().flatten().is_some_and(|b| crate::server::agent_resources::container_of(&b).is_some())
}

/// A new pane for the agent `(id, allowed sites, profile asked for, from a container)`: owned by it, limited to
/// its sites, and browsing as the identity it gets ([`for_agent_open`]). Returns whom it browses as, in words.
pub(crate) fn for_agent_pane(
    state: &AppState,
    meta: &mut MetaMapType,
    (agent_id, allowed, requested, from_container): (&str, Option<&[String]>, Option<&str>, bool),
) -> Result<String, String> {
    meta.extend(crate::server::browser_owner::driver_meta(agent_id));
    crate::server::browser_allowlist::mirror(meta, allowed);
    let owner = profile_owner(state, agent_id);
    for_agent_open(state, meta, &owner, requested, from_container)?;
    // "own": the agent's own profile, which is what an agent should be told apart from the user's.
    let own = format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&owner));
    Ok(if identity_of(meta) == Some(own.as_str()) { "own".to_string() } else { browsing_as(meta) })
}

/// An agent opening a browser tab some other way (`pane.open`, the HTTP pane
/// open) with a `browser:identity`: a named profile only if it is the agent's own or agents may use it.
pub(crate) fn check_agent_may_use(meta: &MetaMapType, owner: &str) -> Result<(), String> {
    let Some(id) = identity_of(meta).and_then(profile_id) else { return Ok(()) };
    let profiles = crate::server::app_api::browser_profiles_list()?;
    match profiles.iter().find(|p| p.id == id) {
        Some(p) if agent_may_use(p, owner) => Ok(()),
        Some(p) => Err(format!("the user hasn't let agents use the browser profile {:?}", p.name)),
        None => Err(format!("there is no browser profile {id:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::browser_profiles_store::agent_profile_id;

    fn profile(id: &str, name: &str, agents_allowed: bool) -> BrowserProfile {
        BrowserProfile { id: id.into(), name: name.into(), color: "#3b82f6".into(), created_at: 0, agents_allowed, owner_agent: None }
    }

    fn agents_own(agent_id: &str) -> BrowserProfile {
        BrowserProfile { owner_agent: Some(agent_id.into()), ..profile(&agent_profile_id(agent_id), agent_id, false) }
    }

    #[test]
    fn only_incognito_and_an_agents_own_profile_are_apart_from_the_persons_sign_ins() {
        let own = agents_own("uid-1");
        let list = || Ok(vec![profile("p-work", "Work", true), profile("p-home", "Home", false), own.clone()]);
        let apart = |identity: Option<&str>, profiles| {
            let mut meta = MetaMapType::new();
            if let Some(i) = identity {
                meta.insert(IDENTITY_META_KEY.into(), json!(i));
            }
            browses_apart_from_the_person(&meta, profiles)
        };
        let own_identity = format!("profile:{}", own.id);
        assert!(apart(Some(&own_identity), list()));
        assert!(apart(Some("incognito:3f0c1a2b"), list()));
        assert!(apart(Some("incognito:3f0c1a2b"), Err("no list".into())), "Incognito needs no list");
        // The person's: Personal, and their profiles, also one they let agents use.
        for identity in [None, Some("profile:p-work"), Some("profile:p-home")] {
            assert!(!apart(identity, list()), "{identity:?}");
        }
        // Not known, or not well formed.
        for identity in ["profile:p-gone", "profile:", "profile:../x", "incognito:3f0c", "incognito:", "incognito", "x", ""] {
            assert!(!apart(Some(identity), list()), "{identity}");
        }
        // The list can't be read, or is empty.
        assert!(!apart(Some(&own_identity), Err("no list".into())));
        assert!(!apart(Some(&own_identity), Ok(Vec::new())));
    }

    /// A pane asked for as Incognito carries a jar of its own and says so, a new one each time; Personal is not one a
    /// container agent can ask for. (With nothing asked, the agent's own profile: `an_agent_with_no_profile_...`.)
    #[tokio::test]
    async fn a_pane_asked_for_incognito_browses_in_a_jar_of_its_own() {
        let state = crate::server::tests::test_state();
        let mut first = MetaMapType::new();
        assert_eq!(for_agent_pane(&state, &mut first, ("kcont", None, Some("incognito"), true)).unwrap(), "incognito");
        assert!(identity_of(&first).is_some_and(is_incognito), "{first:?}");
        let mut other = MetaMapType::new();
        assert_eq!(for_agent_pane(&state, &mut other, ("lark", None, Some("incognito"), false)).unwrap(), "incognito");
        assert_ne!(identity_of(&first), identity_of(&other), "each pane gets a jar of its own");
        let mut asked = MetaMapType::new();
        assert!(for_agent_pane(&state, &mut asked, ("kcont", None, Some("Personal"), true)).is_err());
        assert!(identity_of(&asked).is_none());
    }

    /// With no `profile`, a native and a container agent alike browse as the profile of their own, the same one every
    /// time, and not as each other's; Personal and Incognito stay what they are asked for.
    #[test]
    fn an_agent_with_no_profile_browses_as_its_own_the_same_one_every_time() {
        let (lark, kcont) = (agents_own("lark"), agents_own("kcont"));
        let ps = [profile("p-work", "Work", true), lark.clone(), kcont.clone()];
        let (lark_id, kcont_id) = (agent_profile_id("lark"), agent_profile_id("kcont"));
        for asked in ["", "  ", "own", "Own", "lark", lark_id.as_str()] {
            assert_eq!(identity_for_agent("lark", asked, &ps), Ok(Some(format!("profile:{lark_id}"))), "{asked:?}");
        }
        assert_eq!(identity_for_agent("kcont", "", &ps), Ok(Some(format!("profile:{kcont_id}"))));
        assert_eq!(identity_for_agent("lark", "Personal", &ps), Ok(None), "Personal only when asked for");
        assert_eq!(requested_by_container(None), Ok("own"));
        // Another agent's profile is not offered, and not resolvable, until the user lets agents use it.
        let refused = identity_for_agent("lark", "kcont", &ps).unwrap_err();
        assert!(refused.contains("hasn't let agents use") && refused.contains("lark") && refused.contains("Work"), "{refused}");
        let shared = BrowserProfile { agents_allowed: true, ..kcont };
        assert_eq!(identity_for_agent("lark", "kcont", &[lark.clone(), shared]), Ok(Some(format!("profile:{kcont_id}"))));
        // Its own profile is found before a user's profile of the same name.
        let clash = profile("p-lark", "lark", true);
        assert_eq!(identity_for_agent("lark", "lark", &[clash, lark]), Ok(Some(format!("profile:{lark_id}"))));
        // No profile made yet (the profiles can't be written): it says so rather than browsing as Personal.
        assert!(identity_for_agent("lark", "", &[profile("p-work", "Work", true)]).unwrap_err().contains("couldn't be made"));
        assert!(asks_for_own("lark", None) && asks_for_own("lark", Some("Lark")) && !asks_for_own("lark", Some("incognito")));
    }

    #[test]
    fn an_agent_may_open_its_own_profile_by_pane_open_and_not_anothers() {
        // `check_agent_may_use` reads the profile file; the rule it applies is `agent_may_use`.
        let (mine, theirs) = (agents_own("lark"), agents_own("kcont"));
        assert!(agent_may_use(&mine, "lark") && !agent_may_use(&theirs, "lark"));
        assert!(agent_may_use(&BrowserProfile { agents_allowed: true, ..theirs }, "lark"));
        assert!(!agent_may_use(&profile("p-bank", "Bank", false), "lark"));
    }

    #[test]
    fn a_container_agent_browses_in_its_own_jar_unless_a_shared_profile_is_asked_for() {
        // Nothing asked: its own profile, not the user's Personal profile.
        assert_eq!(requested_by_container(None), Ok("own"));
        assert_eq!(requested_by_container(Some("  ")), Ok("own"));
        // Personal asked for by name is refused, with the way out.
        let refused = requested_by_container(Some("Personal")).unwrap_err();
        assert!(refused.contains("its own profile") && refused.contains("Agents may use it"), "{refused}");
        // A named profile still goes through the usual check, which lets in only shared ones.
        assert_eq!(requested_by_container(Some("Work")), Ok("Work"));
        let ps = [profile("p-work", "Work", true), profile("p-bank", "Bank", false)];
        assert_eq!(identity_for_agent("kcont", "Work", &ps), Ok(Some("profile:p-work".into())));
        assert!(identity_for_agent("kcont", "Bank", &ps).is_err());
        // Incognito really is a fresh jar.
        let jar = identity_for_agent("kcont", "incognito", &ps).unwrap().unwrap();
        assert!(is_incognito(&jar));
    }

    #[test]
    fn an_agent_gets_personal_incognito_or_a_profile_it_is_allowed() {
        let ps = [profile("p-work", "Work", true), profile("p-bank", "Bank", false)];
        assert_eq!(identity_for_agent("lark", "Personal", &ps), Ok(None));
        let a = identity_for_agent("lark", "incognito", &ps).unwrap().unwrap();
        let b = identity_for_agent("lark", "Incognito", &ps).unwrap().unwrap();
        assert!(is_incognito(&a) && is_incognito(&b) && a != b, "a fresh jar each time");
        assert_eq!(identity_for_agent("lark", "work", &ps), Ok(Some("profile:p-work".into())));
        assert_eq!(identity_for_agent("lark", "p-work", &ps), Ok(Some("profile:p-work".into())));
        let refused = identity_for_agent("lark", "Bank", &ps).unwrap_err();
        assert!(refused.contains("hasn't let agents use") && refused.contains("Work"), "{refused}");
        assert!(refused.contains("\"Agents may use it\" for it in Settings → Browser") && !refused.contains("  "), "{refused}");
        let unknown = identity_for_agent("lark", "Nope", &ps).unwrap_err();
        assert!(unknown.contains("no browser profile") && !unknown.contains("Bank"), "{unknown}");
    }

    #[test]
    fn only_well_formed_incognito_identities_pass() {
        assert!(is_incognito("incognito:0f0e2d1c-aaaa-bbbb-cccc-0123456789ab"));
        for bad in ["incognito:short", "incognito:has spaces x", "profile:work", "incognito:", ""] {
            assert!(!is_incognito(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_replayed_layout_gets_fresh_jars_and_keeps_shared_ones_shared() {
        let mut fresh = HashMap::new();
        let mut a = json!({ "view": "browser", IDENTITY_META_KEY: "incognito:aaaaaaaa-1111" });
        let mut b = json!({ "view": "browser", IDENTITY_META_KEY: "incognito:aaaaaaaa-1111" });
        let mut c = json!({ "view": "browser" });
        assert!(refresh_for_replay(&mut a, &mut fresh, 8, None));
        assert!(refresh_for_replay(&mut b, &mut fresh, 8, None));
        assert!(refresh_for_replay(&mut c, &mut fresh, 8, None));
        let ia = a[IDENTITY_META_KEY].as_str().unwrap();
        assert_ne!(ia, "incognito:aaaaaaaa-1111");
        assert!(is_incognito(ia));
        assert_eq!(a[IDENTITY_META_KEY], b[IDENTITY_META_KEY]);
        assert!(c.get(IDENTITY_META_KEY).is_none());
        // Past the jars there are to spare, a tab needing a new one is left out;
        // one sharing a jar already made still comes.
        let mut d = json!({ "view": "browser", IDENTITY_META_KEY: "incognito:dddddddd-4444" });
        assert!(!refresh_for_replay(&mut d, &mut fresh, 1, None));
        let mut e = json!({ "view": "browser", IDENTITY_META_KEY: "incognito:aaaaaaaa-1111" });
        assert!(refresh_for_replay(&mut e, &mut fresh, 1, None));
        // A profile tab comes only while its profile exists, and keeps its id.
        let known: HashSet<String> = ["p-work".to_string()].into();
        let mut f = json!({ "view": "browser", IDENTITY_META_KEY: "profile:p-work" });
        assert!(refresh_for_replay(&mut f, &mut fresh, 0, Some(&known)));
        assert_eq!(f[IDENTITY_META_KEY], json!("profile:p-work"));
        let mut g = json!({ "view": "browser", IDENTITY_META_KEY: "profile:p-gone" });
        assert!(!refresh_for_replay(&mut g, &mut fresh, 0, Some(&known)));
    }

    #[test]
    fn a_popup_pane_inherits_an_incognito_jar_only() {
        let mut opener = Block::default();
        opener.meta.insert(IDENTITY_META_KEY.into(), json!("incognito:bbbbbbbb-2222"));
        let mut meta = MetaMapType::new();
        inherit(&mut meta, &opener);
        assert_eq!(meta[IDENTITY_META_KEY], json!("incognito:bbbbbbbb-2222"));
        let mut meta = MetaMapType::new();
        inherit(&mut meta, &Block::default());
        assert!(meta.get(IDENTITY_META_KEY).is_none());
        let mut work = Block::default();
        work.meta.insert(IDENTITY_META_KEY.into(), json!("profile:p-work"));
        let mut meta = MetaMapType::new();
        inherit(&mut meta, &work);
        assert_eq!(meta[IDENTITY_META_KEY], json!("profile:p-work"));
    }

    #[tokio::test]
    async fn a_new_tab_identity_is_checked() {
        let state = crate::server::tests::test_state();
        let with = |v: Value| {
            let mut m = MetaMapType::new();
            m.insert(IDENTITY_META_KEY.into(), v);
            m
        };
        assert!(check_new_tab(&state, &MetaMapType::new()).is_ok());
        assert!(check_new_tab(&state, &with(json!("incognito:short"))).is_err());
        // Profiles work on every platform: an unknown one is refused as unknown, and no profile passes while the list
        // can't be read (as here, where srv has no shared folder unless the machine gives it one).
        assert!(check_new_tab(&state, &with(json!("profile:p-none"))).is_err());
        let unknown = check_profile("p-none", Some(HashSet::new())).unwrap_err();
        assert!(unknown.contains("there is no browser profile"), "{unknown}");
        let unread = check_profile("p-work", None).unwrap_err();
        assert!(unread.contains("couldn't read the browser profiles"), "{unread}");
        assert!(check_profile("p-work", Some(["p-work".to_string()].into())).is_ok());
        assert!(check_new_tab(&state, &with(json!("profile:Bad Id"))).is_err());
        assert!(check_new_tab(&state, &with(json!(5))).is_err());
        let ok = check_new_tab(&state, &with(json!("incognito:cccccccc-3333")));
        assert!(ok.is_ok(), "{ok:?}");
    }
}
