// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person allowed one agent is that agent's alone: a later agent of the same name gets none of it.

use std::sync::Arc;

use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::people::shared_with;
use crate::server::tests::test_state;
use crate::server::{browser_site_permissions as site, browser_standing as standing, AppState};

const PERSON: &str = "loc:pat";

struct Allowed {
    state: AppState,
    wan: Arc<WanIdentityStore>,
    _dir: tempfile::TempDir,
    name: String,
    uid: String,
    slug: String,
    url: String,
}

/// A new agent definition named `name`: its uid and slug.
fn make_agent(state: &AppState, name: &str) -> (String, String) {
    let mut def = crate::backend::storage::agents::test_agent_def(&uuid::Uuid::new_v4().to_string(), name, "claude", "host", 0, "");
    def.slug.clear();
    state.mstore.agent_def_insert(&mut def).unwrap();
    (def.id, def.slug)
}

fn pairing() -> Pairing {
    Pairing {
        install_id: "install-pat".into(),
        public_key: String::new(),
        host_hint: String::new(),
        person_id: PERSON.into(),
        person_name: "Pat".into(),
        nickname: String::new(),
        relation: Relation::Other,
        made: Made::Code,
        paired_at: 1,
        last_seen_at: 1,
        seal: String::new(),
    }
}

/// An agent with a standing grant, a site permission and a share with another person.
fn allowed() -> Allowed {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    state.mstore.set_wan_identity(wan.clone());
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("forget-{}", &tag[..12]);
    let url = format!("https://{name}.example.com");
    let (uid, slug) = make_agent(&state, &name);
    standing::upsert(&state, &slug, std::slice::from_ref(&url), &["terminal".to_string()], false).unwrap();
    site::upsert(&state, &slug, &url, &["camera".to_string()]).unwrap();
    wan.lan_shares_set_with_uids(PERSON, "agent", &[(slug.clone(), uid.clone())], 1).unwrap();
    Allowed { state, wan, _dir: dir, name, uid, slug, url }
}

fn has_grant(a: &Allowed, pane: &str) -> bool {
    standing::activate_at(&a.state, pane, &a.slug, &a.url).is_some()
}

fn nothing_is_allowed(a: &Allowed, pane: &str) {
    assert!(!has_grant(a, pane), "no standing grant");
    assert!(!site::allowed(&a.state, &a.slug, &a.url, &["camera"]), "no site permission");
    assert!(!shared_with(&a.state, &pairing(), &a.slug), "not shared");
}

#[tokio::test]
async fn deleting_an_agent_takes_what_it_was_allowed_with_it() {
    let a = allowed();
    assert!(has_grant(&a, "forget-pane-1"));
    assert!(site::allowed(&a.state, &a.slug, &a.url, &["camera"]));
    assert!(shared_with(&a.state, &pairing(), &a.slug));

    super::core::delete_agent_definition(&a.state, &a.uid, "test").await.unwrap();
    let (_, slug) = make_agent(&a.state, &a.name);
    assert_eq!(slug, a.slug, "the name is taken again");
    nothing_is_allowed(&a, "forget-pane-2");
    assert!(!standing::list().iter().any(|r| r.agent == a.slug));
    assert!(!site::list().iter().any(|r| r.agent == a.slug));
    assert!(a.wan.lan_shares_get(PERSON, "agent").unwrap().is_empty());
}

/// A delete that left the rows behind (an older build): they name an agent that is gone.
#[tokio::test]
async fn a_row_left_behind_is_not_a_later_agents() {
    let a = allowed();
    a.state.mstore.agent_def_delete(&a.uid).unwrap();
    let (_, slug) = make_agent(&a.state, &a.name);
    assert_eq!(slug, a.slug);
    nothing_is_allowed(&a, "left-pane-1");
}
