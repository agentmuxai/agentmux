// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The credential a host agent's processes hold in place of the instance key.
//!
//! The instance key (`AGENTMUX_AUTH_KEY`) is the person's: the app's window, `muxsh` in a terminal they type in and a peer
//! server hold it, and a request that carries only it is attributed to nobody. A host agent's environment used to carry it
//! too, so a process of the agent's could call as the person would. The agent's processes now carry this grant in the same
//! variable. srv admits it on the routes the key reaches, attributes every request on it to the one agent it was minted for
//! (a header cannot re-point it), and refuses it on the app's own socket. It never stands in for the person: a route that
//! acts for the person refuses a request attributed to an agent.
//!
//! A person's terminal keeps the key. A container agent has its own grant ([`super::container::credential`]); this one is
//! kept apart from it so a handler that treats a container's grant as a container's never sees a host agent's.

use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// Prefix that marks a host agent's grant in logs and bug reports.
pub const PREFIX: &str = "amxh_";

/// Block meta on a pane an agent opened: the agent's uid, written only by srv at open time (a client's meta write and a
/// client-supplied meta are refused it). The pane holds that agent's grant, not the instance key.
pub const META_KEY_OPENED_BY_AGENT: &str = "pane:openedbyagent";

const KEY_VAR: &str = "AGENTMUX_AUTH_KEY";
const TOKEN_VAR: &str = "AGENTMUX_AGENT_TOKEN";

/// What a grant was minted for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostGrant {
    /// The agent's block.
    pub block_id: String,
    /// The agent's own `AGENTMUX_AGENT_TOKEN` when the grant was last handed out: every request on the grant is attributed to
    /// it, whatever header the request carries.
    pub agent_token: String,
}

#[derive(Default)]
struct Registry {
    by_digest: HashMap<[u8; 32], HostGrant>,
    by_block: HashMap<String, String>,
    /// The other blocks a block's grant was handed to: its shells and the panes its agent opened.
    also_held_by: HashMap<String, HashSet<String>>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

// Looked up by a keyed digest (the key is this run's own), so the time a lookup takes depends on the digest and not on how much
// of a guess matches.
fn digest(grant: &str) -> [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut key = [0u8; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key
    });
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("an HMAC takes a key of any length");
    mac.update(grant.as_bytes());
    mac.finalize().into_bytes().into()
}

/// Who holds a block's grant in the transcript withhold registry: dropped with the grant ([`revoke_block`]).
fn withhold_owner(block_id: &str) -> String {
    format!("host-grant:{block_id}")
}

/// The block's grant: minted on first use and reused after, with the agent's token refreshed from this hand-out.
pub fn key_for_block(block_id: &str, agent_token: &str) -> String {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let grant = reg
        .by_block
        .get(block_id)
        .cloned()
        .unwrap_or_else(|| format!("{PREFIX}{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()));
    // A grant an agent's process holds is never written into a transcript, for as long as it works.
    crate::backend::transcript::withhold::hold(&withhold_owner(block_id), &grant, None);
    reg.by_block.insert(block_id.to_string(), grant.clone());
    reg.by_digest.insert(digest(&grant), HostGrant { block_id: block_id.to_string(), agent_token: agent_token.trim().to_string() });
    grant
}

/// What `grant` was minted for, if it is one srv holds.
pub fn grant_for(grant: &str) -> Option<HostGrant> {
    if !grant.starts_with(PREFIX) {
        return None;
    }
    registry().lock().unwrap_or_else(|e| e.into_inner()).by_digest.get(&digest(grant)).cloned()
}

/// Records that the processes of `holder_block` were handed `grant`. Nothing for a value that is no grant.
pub fn note_holder(grant: &str, holder_block: &str) {
    let Some(of) = grant_for(grant).map(|g| g.block_id) else { return };
    if of != holder_block {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        reg.also_held_by.entry(of).or_default().insert(holder_block.to_string());
    }
}

/// The blocks whose processes were handed the grant of `block_id`: that block first.
pub fn holder_blocks(block_id: &str) -> Vec<String> {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let others = reg.also_held_by.get(block_id).into_iter().flatten().cloned();
    std::iter::once(block_id.to_string()).chain(others).collect()
}

/// Ends the block's grant: what still holds it can no longer reach srv.
pub fn revoke_block(block_id: &str) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(grant) = reg.by_block.remove(block_id) {
        reg.by_digest.remove(&digest(&grant));
    }
    reg.also_held_by.remove(block_id);
    crate::backend::transcript::withhold::release(&withhold_owner(block_id));
}

/// Ends every credential a block's processes hold: a host agent's grant and a container agent's.
pub fn revoke_credentials(block_id: &str) {
    revoke_block(block_id);
    super::container::credential::revoke_block(block_id);
}

/// Puts the block's grant in `env` where the instance key is, for an agent that has a token. An environment with no key, or
/// with no token to attribute the grant to, is left as it is.
pub fn swap_key_in(env: &mut HashMap<String, String>, block_id: &str) -> bool {
    let token = env.get(TOKEN_VAR).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    match (env.contains_key(KEY_VAR), token) {
        (true, Some(token)) => {
            env.insert(KEY_VAR.to_string(), key_for_block(block_id, &token));
            true
        }
        (true, None) => {
            tracing::warn!(block_id, "this agent has no token, so its environment keeps the instance key instead of a grant");
            false
        }
        _ => false,
    }
}

/// [`swap_key_in`] for a spawn environment of the agent in `block_meta`, unless it is a container agent's (which gets its
/// container grant where it is exec'd).
pub fn swap_key_for_spawn(env: &mut HashMap<String, String>, block_id: &str, block_meta: &crate::backend::obj::MetaMapType) {
    if !super::runtime_adapter::RuntimeKind::of_block_meta(block_meta).is_container() {
        swap_key_in(env, block_id);
    }
}

/// The grant for the agent whose block is `agent_block_id`, from the token its row holds: for a process srv starts for the
/// agent outside the agent's own environment (the shell it runs commands in). `None` for a block that is no agent's.
pub fn key_for_agent_block(mstore: &crate::backend::storage::store::Store, agent_block_id: &str) -> Option<String> {
    let instance = mstore.instance_get_active_for_block(agent_block_id).ok().flatten().filter(|i| !i.id.trim().is_empty())?;
    let token = mstore.agent_token_ensure(&instance.id).ok().filter(|t| !t.trim().is_empty())?;
    Some(key_for_block(agent_block_id, &token))
}

/// Records on a new pane's meta which agent opened it (`opener`, the uid srv verified from the caller), and nothing a client
/// wrote there.
pub fn note_opener(meta: &mut crate::backend::obj::MetaMapType, opener: Option<&str>) {
    meta.remove(META_KEY_OPENED_BY_AGENT);
    if let Some(uid) = opener.map(str::trim).filter(|u| !u.is_empty()) {
        meta.insert(META_KEY_OPENED_BY_AGENT.to_string(), serde_json::json!(uid));
    }
}

/// The grant for the agent with `agent_uid`, through the block it last launched in. `None` when it has none, and when that
/// block now runs a different agent: a block's grant is for the agent it runs, never for whoever opened a pane from it earlier.
// The `lives_on` fallback scans every block on each spawn that needs it; use an index by agent id if spawn latency shows it.
pub fn key_for_agent_uid(mstore: &crate::backend::storage::store::Store, agent_uid: &str) -> Option<String> {
    let agent_uid = agent_uid.trim();
    let launched = mstore.instance_get(agent_uid).ok().flatten().map(|i| i.block_id).filter(|b| !b.is_empty());
    let lives_on = || {
        let blocks = mstore.get_all::<crate::backend::obj::Block>().ok()?;
        blocks.into_iter().find(|b| crate::backend::obj::block_meta_agent_id(&b.meta) == Some(agent_uid)).map(|b| b.oid)
    };
    let block = launched.or_else(lives_on)?;
    let runs_it = mstore.instance_get_active_for_block(&block).ok().flatten().is_some_and(|i| i.id == agent_uid);
    runs_it.then(|| key_for_agent_block(mstore, &block)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_grant_is_reused_per_block_names_its_agent_and_is_revocable() {
        let a = key_for_block("hg-block-a", "tok-a");
        assert!(a.starts_with(PREFIX));
        assert_eq!(key_for_block("hg-block-a", "tok-a2"), a);
        assert_ne!(key_for_block("hg-block-b", "tok-b"), a);
        let grant = grant_for(&a).unwrap();
        assert_eq!((grant.block_id.as_str(), grant.agent_token.as_str()), ("hg-block-a", "tok-a2"));
        revoke_block("hg-block-a");
        assert_eq!(grant_for(&a), None);
        assert_ne!(key_for_block("hg-block-a", "tok-a"), a);
    }

    #[test]
    fn the_holders_of_a_grant_are_its_block_and_what_it_was_handed_to() {
        let grant = key_for_block("hg-held", "tok");
        note_holder(&grant, "hg-held");
        note_holder(&grant, "hg-held-shell");
        note_holder("instance-key", "hg-persons-terminal");
        assert_eq!(holder_blocks("hg-held"), vec!["hg-held".to_string(), "hg-held-shell".to_string()]);
        revoke_block("hg-held");
        assert_eq!(holder_blocks("hg-held"), vec!["hg-held".to_string()]);
    }

    #[test]
    fn what_is_not_a_grant_srv_holds_has_none() {
        assert_eq!(grant_for("amxh_not-a-real-grant"), None);
        assert_eq!(grant_for("amxc_whatever"), None);
        assert_eq!(grant_for("0b8e0c52-1b4e-4d3f-9a53-8a0c1d2e3f40"), None);
        assert_eq!(grant_for(""), None);
    }

    #[test]
    fn the_opener_is_what_srv_verified_and_never_what_a_client_wrote() {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(META_KEY_OPENED_BY_AGENT.to_string(), serde_json::json!("uid-someone-else"));
        note_opener(&mut meta, None);
        assert!(!meta.contains_key(META_KEY_OPENED_BY_AGENT), "a client-supplied opener is dropped");
        meta.insert(META_KEY_OPENED_BY_AGENT.to_string(), serde_json::json!("uid-someone-else"));
        note_opener(&mut meta, Some(" uid-opener "));
        assert_eq!(meta[META_KEY_OPENED_BY_AGENT], serde_json::json!("uid-opener"));
        note_opener(&mut meta, Some(" "));
        assert!(!meta.contains_key(META_KEY_OPENED_BY_AGENT));
    }

    #[test]
    fn the_key_is_swapped_only_for_an_agent_with_a_token() {
        let mut agent = env(&[(KEY_VAR, "instance-key"), (TOKEN_VAR, "tok"), ("FOO", "bar")]);
        assert!(swap_key_in(&mut agent, "hg-swap-a"));
        let grant = agent.get(KEY_VAR).unwrap();
        assert!(grant.starts_with(PREFIX));
        assert_ne!(grant, "instance-key");
        assert_eq!(grant_for(grant).unwrap().agent_token, "tok");
        assert_eq!(agent.get("FOO").map(String::as_str), Some("bar"));

        let mut no_token = env(&[(KEY_VAR, "instance-key")]);
        assert!(!swap_key_in(&mut no_token, "hg-swap-b"));
        assert_eq!(no_token.get(KEY_VAR).map(String::as_str), Some("instance-key"));

        let mut blank = env(&[(KEY_VAR, "instance-key"), (TOKEN_VAR, "  ")]);
        assert!(!swap_key_in(&mut blank, "hg-swap-c"));

        let mut no_key = env(&[(TOKEN_VAR, "tok")]);
        assert!(!swap_key_in(&mut no_key, "hg-swap-d"));
        assert!(!no_key.contains_key(KEY_VAR));
    }
}
