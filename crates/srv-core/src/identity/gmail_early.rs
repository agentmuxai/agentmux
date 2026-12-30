// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Gmail for early users, on a Google client of its own.
//!
//! Gmail's scope is restricted: until Google has reviewed AgentMux for it, a client that asks for it is
//! shown to the person as unverified, and Google lets at most 100 people grant it, for the project's
//! whole life. That client is kept apart from the verified one (Drive and Calendar), so no Drive user ever
//! sees an unverified screen and the verified client's review is not disturbed. A person who connects Gmail
//! gets a Google account of its own for it; the grants agents hold are per account and service, so an agent
//! reads Gmail and Drive the same way as before.
//!
//! Who may still start: `config/gmail-early-access.json` in the public repository says whether early
//! access is open. It holds that one word and no count. It is read on a short cache and fails open: a
//! network that can't reach it must not stop a person Google would still let in, and at the cap Google
//! itself refuses. Closing early access is a change to that file, not a release.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::backend::google::Service;
use crate::backend::storage::google_grants::GrantLevel;
use crate::backend::storage::store::{IdentityAccount, Store};
use crate::backend::storage::StoreError;
use crate::identity::google_offered::service_of_scope;
use crate::identity::oauth_client::{FlowTarget, ResolvedClient};
use crate::identity::oauth_tokens::ClientMode;

/// The early-access client's id, from its own Google project. Public: it is in every authorization URL.
pub const CLIENT_ID: &str = "201227173592-l00n4vi7it86gj2e488baa70259nuq6h.apps.googleusercontent.com";

/// The variable that carries the client's secret, at build time (the release build injects it) and at run
/// time (a developer's build, a test), as for the verified client.
pub const SECRET_VAR: &str = "AGENTMUX_GMAIL_EARLY_CLIENT_SECRET";

/// Where the open or closed answer is read.
const STATUS_URL: &str = "https://raw.githubusercontent.com/agentmuxai/agentmux/main/config/gmail-early-access.json";
/// How long an answer is trusted.
const FRESH_FOR: Duration = Duration::from_secs(600);
/// How long to wait for it.
const FETCH_TIMEOUT: Duration = Duration::from_secs(3);

/// What the person is told when early access is full.
pub const FULL: &str = "Gmail early access is full for now. AgentMux is arranging Google's security review, which opens Gmail to everyone; it comes back then.";
/// What the person is told when Gmail is asked of an account that was made for something else.
pub const OWN_CONNECTION: &str =
    "Gmail is its own connection: connect Gmail from Connectors, which makes a separate Google connection for it. Drive and Calendar stay as they are.";
/// What the person is told when a request mixes Gmail with another Google service.
pub const GMAIL_ALONE: &str = "Gmail early access connects Gmail alone: connect Drive or Calendar as their own connections.";

/// The client's secret in this build, if it has one.
pub fn client_secret() -> Option<String> {
    let clean = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    std::env::var(SECRET_VAR).ok().as_deref().and_then(clean).or_else(|| option_env!("AGENTMUX_GMAIL_EARLY_CLIENT_SECRET").and_then(clean))
}

/// Whether this build can connect Gmail on the early-access client (it has the client's secret).
pub fn available() -> bool {
    client_secret().is_some()
}

/// Whether `scope` is one of Gmail's.
pub fn is_gmail_scope(scope: &str) -> bool {
    service_of_scope(scope) == Some("gmail")
}

/// Whether `account` was made on the early-access client.
pub fn account_is_early(account: &IdentityAccount) -> bool {
    crate::identity::oauth_tokens::account_client(account).is_some_and(|(_, id)| id == CLIENT_ID)
}

/// Whether Gmail can't be added to `account`, so asking for more of Gmail on it means a new connection for
/// the same address: a sign-in on AgentMux's own client that is not the early-access one, in a build that has it.
pub fn needs_own_connection(account: &IdentityAccount) -> bool {
    needs_own_connection_with(account, available())
}

fn needs_own_connection_with(account: &IdentityAccount, have_secret: bool) -> bool {
    have_secret
        && crate::identity::oauth_tokens::account_client(account)
            .is_some_and(|(mode, id)| mode == ClientMode::Builtin && id != CLIENT_ID)
}

fn address(account: &IdentityAccount) -> Option<String> {
    account.context.get("email").and_then(serde_json::Value::as_str).map(str::to_ascii_lowercase).filter(|e| !e.is_empty())
}

/// Whether `new` is the Gmail connection that stands in for `old`: the same address, where `old` is a sign-in
/// that can't be given more of Gmail.
pub fn stands_in_for(new: &IdentityAccount, old: &IdentityAccount) -> bool {
    new.id != old.id
        && account_is_early(new)
        && needs_own_connection_with(old, true)
        && address(new).is_some_and(|email| address(old) == Some(email))
}

/// A Gmail connection just made takes over the agents' Gmail access that another sign-in of the same address
/// held. A sign-in made before Gmail had its own client can't be given more of Gmail, so the person connects
/// the address again: agents that read through the old sign-in now read through this one, and the address
/// stays one thing to grant. The old sign-in keeps its other services, and its Gmail permission at Google
/// stays until the person removes that sign-in. Returns how many grants moved.
pub fn take_over_grants(accounts: &[&Store], grants: &Store, new: &IdentityAccount, now_ms: i64) -> Result<usize, StoreError> {
    if !account_is_early(new) {
        return Ok(0);
    }
    let granted = crate::backend::google::access::granted_scopes_of(new);
    if !Service::Gmail.scopes(GrantLevel::Read).iter().all(|s| granted.contains(s)) {
        // The person left Gmail unticked: the old sign-in's access is what works.
        return Ok(0);
    }
    // Only sign-ins that can't be given more of Gmail: a client of the person's own keeps its agents.
    let mut old = std::collections::BTreeMap::new();
    for store in accounts {
        for a in store.identity_list(Some("google"))? {
            if stands_in_for(new, &a) {
                old.insert(a.id.clone(), crate::backend::google::access::granted_scopes_of(&a));
            }
        }
    }
    let can = |scopes: &[String], level: GrantLevel| Service::Gmail.scopes(level).iter().all(|s| scopes.contains(s));
    let mut moved = 0;
    for (id, scopes) in old {
        for grant in grants.google_grants_for_account(&id)?.into_iter().filter(|g| g.service == "gmail") {
            // A level that works where it is and would not on the new connection stays.
            if can(&scopes, grant.level) && !can(&granted, grant.level) {
                continue;
            }
            let held = grants.google_grant_get(&grant.agent_id, &new.id, "gmail")?;
            let level = held.map_or(grant.level, |h| h.max(grant.level));
            grants.google_grant_set(&grant.agent_id, &new.id, "gmail", Some(level), now_ms)?;
            grants.google_grant_set(&grant.agent_id, &id, "gmail", None, now_ms)?;
            moved += 1;
        }
    }
    Ok(moved)
}

/// [`take_over_grants`] once a connect has saved its account: the connect stands whatever becomes of the move.
/// Anything but a connection on the early-access client moves nothing.
pub fn take_over_after_connect(accounts: &[&Store], grants: &Store, account: &IdentityAccount, now_ms: i64) {
    match take_over_grants(accounts, grants, account, now_ms) {
        Ok(0) => {}
        Ok(moved) => tracing::info!(target: "google", account_id = %account.id, moved, "google: agents' Gmail access moved to the new connection"),
        Err(e) => tracing::warn!(target: "google", account_id = %account.id, error = %e, "google: agents' Gmail access not moved"),
    }
}

/// What a connect starts on, as far as the choice of client cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A new Google connection.
    New,
    /// An existing one, made on the early-access client (`early`) or on another.
    Existing { early: bool },
}

impl Target {
    pub fn of(target: &FlowTarget) -> Self {
        match target {
            FlowTarget::New { .. } => Target::New,
            FlowTarget::Existing(account) => Target::Existing { early: account_is_early(account) },
        }
    }
}

/// The client a Google connect runs with, given the scopes it asks for.
///
/// Only AgentMux's own client moves (a client the person brought is left alone), and only in a build that has
/// the early-access secret. Gmail goes to the early-access client; anything else stays where it was. A
/// connect that starts a new Gmail connection is refused while early access is closed; one that renews a
/// Gmail connection already made is not (that person is already counted).
pub fn route(
    provider: &str,
    client: ResolvedClient,
    requested: &[String],
    target: &Target,
) -> Result<ResolvedClient, String> {
    route_with(provider, client, requested, target, available(), open())
}

fn route_with(
    provider: &str,
    client: ResolvedClient,
    requested: &[String],
    target: &Target,
    have_secret: bool,
    is_open: bool,
) -> Result<ResolvedClient, String> {
    if provider != "google" || client.mode != ClientMode::Builtin || !have_secret {
        return Ok(client);
    }
    let asks_gmail = requested.iter().any(|s| is_gmail_scope(s));
    let on_early = matches!(target, Target::Existing { early: true });
    if !asks_gmail && !on_early {
        return Ok(client);
    }
    if matches!(target, Target::Existing { early: false }) {
        return Err(OWN_CONNECTION.to_string());
    }
    if requested.iter().any(|s| service_of_scope(s).is_some_and(|svc| svc != "gmail")) {
        return Err(GMAIL_ALONE.to_string());
    }
    if matches!(target, Target::New) && !is_open {
        return Err(FULL.to_string());
    }
    Ok(ResolvedClient { client_id: CLIENT_ID.to_string(), client_secret: client_secret_if(have_secret), mode: ClientMode::Builtin })
}

fn client_secret_if(have_secret: bool) -> Option<String> {
    have_secret.then(client_secret).flatten()
}

// ── The open or closed answer ──────────────────────────────────────────────

/// The last read of the status file: when it was tried (a failed try counts) and what it said, if it ever
/// said.
struct Answer {
    attempted: Option<Instant>,
    open: Option<bool>,
}

impl Answer {
    const fn new() -> Self {
        Answer { attempted: None, open: None }
    }

    /// Whether the last try is recent enough that another is not due.
    fn fresh(&self) -> bool {
        self.attempted.is_some_and(|at| at.elapsed() < FRESH_FOR)
    }

    /// Note a try that read `body` (or nothing). A try that read nothing leaves the last answer as it was.
    fn record(&mut self, body: Option<&str>) {
        self.attempted = Some(Instant::now());
        if let Some(body) = body {
            self.open = Some(parse_open(body));
        }
    }

    fn is_open(&self) -> bool {
        self.open.is_none_or(|open| open)
    }
}

static ANSWER: Mutex<Answer> = Mutex::new(Answer::new());

fn answer() -> std::sync::MutexGuard<'static, Answer> {
    ANSWER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether early access takes new people, as last read; open until an answer says otherwise.
pub fn open() -> bool {
    answer().is_open()
}

/// What `status_body` says: closed only for a file that says `"open": false`. Anything else, a file that
/// can't be read included, leaves it open.
pub fn parse_open(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| v.get("open").and_then(serde_json::Value::as_bool)).unwrap_or(true)
}

/// Read the answer again if the last try is older than [`FRESH_FOR`]. Never fails: a read that doesn't
/// come back leaves the last answer (open, at first), and still counts as a try, so an unreachable file
/// costs one wait per window, not one per call. A build without the early-access secret never reads it.
pub async fn refresh() {
    if !available() || answer().fresh() {
        return;
    }
    let fetched = async {
        let reply = crate::identity::oauth_client::http().get(STATUS_URL).timeout(FETCH_TIMEOUT).send().await.ok()?;
        if !reply.status().is_success() {
            return None;
        }
        reply.text().await.ok()
    }
    .await;
    answer().record(fetched.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin() -> ResolvedClient {
        ResolvedClient { client_id: "main.apps.googleusercontent.com".into(), client_secret: Some("s".into()), mode: ClientMode::Builtin }
    }

    fn scopes(names: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = ["openid", "email", "profile"].iter().map(|s| s.to_string()).collect();
        v.extend(names.iter().map(|n| format!("https://www.googleapis.com/auth/{n}")));
        v
    }

    #[test]
    fn a_new_gmail_connection_goes_to_the_early_access_client_and_drive_stays_on_the_verified_one() {
        let target = Target::New;
        let early = route_with("google", builtin(), &scopes(&["gmail.readonly"]), &target, true, true).unwrap();
        assert_eq!(early.client_id, CLIENT_ID);
        let drive = route_with("google", builtin(), &scopes(&["drive.file"]), &target, true, true).unwrap();
        assert_eq!(drive.client_id, "main.apps.googleusercontent.com");
        let signin = route_with("google", builtin(), &scopes(&[]), &target, true, true).unwrap();
        assert_eq!(signin.client_id, "main.apps.googleusercontent.com");
    }

    #[test]
    fn a_build_without_the_secret_and_a_client_the_person_brought_are_left_as_they_were() {
        let gmail = scopes(&["gmail.readonly"]);
        let without = route_with("google", builtin(), &gmail, &Target::New, false, true).unwrap();
        assert_eq!(without.client_id, "main.apps.googleusercontent.com");
        let byo = ResolvedClient { mode: ClientMode::Byo, ..builtin() };
        assert_eq!(route_with("google", byo, &gmail, &Target::New, true, true).unwrap().client_id, "main.apps.googleusercontent.com");
        assert_eq!(route_with("github", builtin(), &gmail, &Target::New, true, true).unwrap().client_id, "main.apps.googleusercontent.com");
    }

    #[test]
    fn gmail_is_never_added_to_an_account_made_for_something_else_and_never_mixed_with_another_service() {
        let gmail = scopes(&["gmail.readonly"]);
        let on_other = route_with("google", builtin(), &gmail, &Target::Existing { early: false }, true, true);
        assert_eq!(on_other.unwrap_err(), OWN_CONNECTION);
        let mixed = route_with("google", builtin(), &scopes(&["gmail.readonly", "drive.file"]), &Target::New, true, true);
        assert_eq!(mixed.unwrap_err(), GMAIL_ALONE);
        let drive_on_early = route_with("google", builtin(), &scopes(&["drive.file"]), &Target::Existing { early: true }, true, true);
        assert_eq!(drive_on_early.unwrap_err(), GMAIL_ALONE, "a Gmail account asked for Drive");
    }

    #[test]
    fn when_early_access_is_full_a_new_person_is_told_and_a_reconnect_still_goes_through() {
        let gmail = scopes(&["gmail.readonly"]);
        let new = route_with("google", builtin(), &gmail, &Target::New, true, false);
        assert_eq!(new.unwrap_err(), FULL);
        let again = route_with("google", builtin(), &gmail, &Target::Existing { early: true }, true, false).unwrap();
        assert_eq!(again.client_id, CLIENT_ID);
        let drive = route_with("google", builtin(), &scopes(&["drive.file"]), &Target::New, true, false).unwrap();
        assert_eq!(drive.client_id, "main.apps.googleusercontent.com", "Drive is not Gmail's to close");
    }

    fn google(id: &str, email: &str, client_id: &str, scopes: &[&str]) -> IdentityAccount {
        IdentityAccount {
            id: id.into(),
            name: format!("google-{id}"),
            provider: "google".into(),
            kind: "oauth".into(),
            display_name: String::new(),
            secret_ref: crate::backend::storage::identities::SecretRef::Env { env_var: "X".into() },
            context: serde_json::json!({
                "email": email,
                "granted_scopes": scopes.iter().map(|s| format!("https://www.googleapis.com/auth/{s}")).collect::<Vec<_>>(),
                "oauth_client": { "mode": "builtin", "client_id": client_id },
            }),
            status: "valid".into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn stored(accounts: &[&IdentityAccount]) -> Store {
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        for a in accounts {
            store.identity_upsert(a).unwrap();
        }
        store
    }

    #[test]
    fn a_new_gmail_connection_takes_over_the_address_agents_and_leaves_other_services_and_addresses() {
        let old = google("old", "Me@Example.com", "main.apps.googleusercontent.com", &["gmail.readonly", "drive.file"]);
        let other = google("other", "you@example.com", "main.apps.googleusercontent.com", &["gmail.readonly"]);
        let new = google("new", "me@example.com", CLIENT_ID, &["gmail.readonly", "gmail.compose", "gmail.modify"]);
        let store = stored(&[&old, &other, &new]);
        store.google_grant_set("reader", "old", "gmail", Some(GrantLevel::Read), 1).unwrap();
        store.google_grant_set("reader", "old", "drive", Some(GrantLevel::Read), 1).unwrap();
        store.google_grant_set("writer", "old", "gmail", Some(GrantLevel::Write), 1).unwrap();
        store.google_grant_set("writer", "new", "gmail", Some(GrantLevel::Read), 1).unwrap();
        store.google_grant_set("elsewhere", "other", "gmail", Some(GrantLevel::Read), 1).unwrap();

        assert_eq!(take_over_grants(&[&store], &store, &new, 2).unwrap(), 2);
        let level = |agent: &str, account: &str, service: &str| store.google_grant_get(agent, account, service).unwrap();
        assert_eq!((level("reader", "new", "gmail"), level("reader", "old", "gmail")), (Some(GrantLevel::Read), None));
        assert_eq!(level("reader", "old", "drive"), Some(GrantLevel::Read), "Drive stays where it was");
        assert_eq!(level("writer", "new", "gmail"), Some(GrantLevel::Write), "the higher level is kept");
        assert_eq!(level("elsewhere", "other", "gmail"), Some(GrantLevel::Read), "another address is not touched");
        assert_eq!(take_over_grants(&[&store], &store, &new, 3).unwrap(), 0, "nothing is left to move");
    }

    #[test]
    fn nothing_moves_to_a_connection_without_gmail_or_off_the_early_client() {
        let old = google("old", "me@example.com", "main.apps.googleusercontent.com", &["gmail.readonly"]);
        let store = stored(&[&old]);
        store.google_grant_set("reader", "old", "gmail", Some(GrantLevel::Read), 1).unwrap();
        let unticked = google("new", "me@example.com", CLIENT_ID, &[]);
        let drive = google("d", "me@example.com", "main.apps.googleusercontent.com", &["gmail.readonly"]);
        for new in [&unticked, &drive] {
            assert_eq!(take_over_grants(&[&store], &store, new, 2).unwrap(), 0);
        }
        assert_eq!(store.google_grant_get("reader", "old", "gmail").unwrap(), Some(GrantLevel::Read));
    }

    #[test]
    fn a_client_the_person_brought_keeps_its_agents_and_working_write_is_not_taken_away() {
        let mut brought = google("byo", "me@example.com", "own.apps.googleusercontent.com", &["gmail.readonly"]);
        brought.context["oauth_client"]["mode"] = serde_json::json!("byo");
        let writes = google("old", "me@example.com", "main.apps.googleusercontent.com", &["gmail.readonly", "gmail.compose", "gmail.modify"]);
        let read_only_new = google("new", "me@example.com", CLIENT_ID, &["gmail.readonly"]);
        let store = stored(&[&brought, &writes, &read_only_new]);
        store.google_grant_set("own", "byo", "gmail", Some(GrantLevel::Read), 1).unwrap();
        store.google_grant_set("writer", "old", "gmail", Some(GrantLevel::Write), 1).unwrap();
        assert_eq!(take_over_grants(&[&store], &store, &read_only_new, 2).unwrap(), 0);
        assert_eq!(store.google_grant_get("own", "byo", "gmail").unwrap(), Some(GrantLevel::Read));
        assert_eq!(store.google_grant_get("writer", "old", "gmail").unwrap(), Some(GrantLevel::Write));
    }

    #[test]
    fn only_a_sign_in_on_agentmux_own_other_client_needs_a_connection_of_its_own() {
        let old = google("old", "me@example.com", "main.apps.googleusercontent.com", &[]);
        let early = google("new", "me@example.com", CLIENT_ID, &[]);
        let mut brought = old.clone();
        brought.context["oauth_client"]["mode"] = serde_json::json!("byo");
        assert!(needs_own_connection_with(&old, true));
        assert!(!needs_own_connection_with(&old, false), "a build without the early client adds Gmail where it is");
        assert!(!needs_own_connection_with(&early, true));
        assert!(!needs_own_connection_with(&brought, true));
    }

    #[test]
    fn the_status_file_closes_early_access_only_when_it_says_so() {
        assert!(parse_open(r#"{"open": true}"#));
        assert!(!parse_open(r#"{"open": false}"#));
        for unreadable in ["", "not json", "{}", r#"{"open": "no"}"#, "[]"] {
            assert!(parse_open(unreadable), "{unreadable:?} leaves it open");
        }
    }

    #[test]
    fn the_committed_status_file_is_a_boolean_the_app_can_read() {
        let body = include_str!("../../../../config/gmail-early-access.json");
        let value: serde_json::Value = serde_json::from_str(body).expect("the status file is JSON");
        assert!(value.get("open").is_some_and(serde_json::Value::is_boolean), "it names open as true or false: {body}");
        assert_eq!(value.as_object().map(|o| o.len()), Some(1), "and says nothing else: no count of people");
    }

    #[test]
    fn a_failed_read_counts_as_a_try_and_keeps_the_last_answer() {
        let mut answer = Answer::new();
        assert!(!answer.fresh(), "nothing was tried yet");
        assert!(answer.is_open(), "open until an answer says otherwise");
        answer.record(None);
        assert!(answer.fresh(), "a failed try inside the window is not repeated");
        assert!(answer.is_open());
        answer.record(Some(r#"{"open": false}"#));
        assert!(!answer.is_open());
        answer.record(None);
        assert!(!answer.is_open(), "a later failed read leaves the closed answer as it was");
    }

    #[test]
    fn an_old_try_is_due_again() {
        let mut answer = Answer::new();
        answer.record(Some(r#"{"open": true}"#));
        answer.attempted = Instant::now().checked_sub(FRESH_FOR + Duration::from_secs(1));
        assert!(!answer.fresh());
    }
}
