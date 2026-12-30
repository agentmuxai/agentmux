// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Vault` `import`: what is checked before the person is asked, how the secret is read and picked, what is kept, and
//! that no value is in any answer, error or history row
//! (docs/specs/SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md §7, §11). Secret ids are invented.

use std::sync::Arc;

use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::vault::VaultActivityRow;
use crate::backend::vault::history::Asker;
use crate::backend::vault::vaults::VaultAgents;
use crate::backend::vault::{create_in, reveal_confirmed as reveal};
use crate::identity::aws_broker::mint::tests::Fake;
use crate::identity::aws_broker::mint::{RunOutput, RunError};

const VALUE: &str = "imported-sentinel-8841-pq";
const REASON: &str = "copy the staging database password for task 28071";
const USER: &str = "svc-intranet-user";

fn store() -> Arc<Store> {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    Arc::new(s)
}

fn source(id: &str, key: Option<&str>) -> Source {
    Source { aws_secret_id: id.into(), key: key.map(String::from), user_key: None, region: Some("eu-west-1".into()), profile: None }
}

fn request(src: Source) -> ImportRequest {
    ImportRequest { source: src, kind: "api-key".into(), label: "Staging database".into(), fields: Default::default(), vault: None, id: None, reason: Some(REASON.into()), refs: vec!["task 28071".into()], share: false }
}

fn plan(s: &Store, req: &ImportRequest) -> Plan {
    check(s, req, "builder").unwrap()
}

fn json_secret() -> String {
    // What the CLI prints for `--query SecretString --output json`: a JSON string holding a JSON object.
    serde_json::to_string(&format!(r#"{{"db":{{"password":"{VALUE}","port":5432,"tags":["a"]}},"user":"app"}}"#)).unwrap()
}

fn plain_secret() -> String {
    serde_json::to_string(VALUE).unwrap()
}

fn rows(s: &Store) -> Vec<VaultActivityRow> {
    s.vault_activity_all().unwrap()
}

/// No value, in any of the places an import writes.
fn nothing_leaked(s: &Store, texts: &[&str]) {
    for row in rows(s) {
        assert!(!format!("{row:?}").contains(VALUE), "a history row holds the value: {row:?}");
    }
    for t in texts {
        assert!(!t.contains(VALUE), "the value is in {t}");
    }
}

#[test]
fn the_source_is_held_to_a_narrow_character_set() {
    let ok = check_source(&Source { aws_secret_id: " staging/db-creds ".into(), key: Some(" db.password ".into()), user_key: None, region: Some("us-gov-west-1".into()), profile: Some("work-read".into()) }).unwrap();
    assert_eq!((ok.aws_secret_id.as_str(), ok.key.as_deref(), ok.region.as_deref()), ("staging/db-creds", Some("db.password"), Some("us-gov-west-1")));
    let full = "staging/db-AbCdEf:with:colons";
    assert!(check_source(&source(full, None)).is_ok(), "a secret's full name (an ARN has colons) is a secret id");

    for bad in ["", "-leading", "has space", "semi;colon", "new\nline", "back`tick", "dollar$x", &"x".repeat(513)] {
        assert!(check_source(&source(bad, None)).is_err(), "{bad:?} must be refused");
    }
    for bad in ["", ".a", "a.", "a..b", "a b", "a;b", "-a", "a/b"] {
        let key = bad.to_string();
        let got = check_source(&Source { key: Some(key), ..source("ok", None) });
        // An empty key means "the whole secret"; the rest are refused.
        assert_eq!(got.is_err(), !bad.is_empty(), "key {bad:?}");
    }
    for bad in ["us east", "useast1", "us-east", "US-EAST-1", "us-east-1; rm", "x-1"] {
        assert!(check_source(&Source { region: Some(bad.into()), ..source("ok", None) }).is_err(), "region {bad:?}");
    }
    for bad in ["-p", "p q", "p;q", "p\nq"] {
        assert!(check_source(&Source { profile: Some(bad.into()), ..source("ok", None) }).is_err(), "profile {bad:?}");
    }
}

#[test]
fn a_missing_or_short_reason_is_refused_before_anything_else() {
    let s = store();
    for reason in [None, Some("".to_string()), Some("because".to_string())] {
        let req = ImportRequest { reason, ..request(source("staging/db", None)) };
        let err = check(&s, &req, "builder").unwrap_err();
        assert!(err.contains("reason"), "{err}");
    }
}

#[test]
fn an_agent_cannot_import_a_login_with_extra_origins() {
    let s = store();
    let fields = [("site".to_string(), "https://signin.example.com".to_string()), ("also_sites".to_string(), "https://evil.example.net".to_string())].into();
    let err = check(&s, &ImportRequest { kind: "login".into(), fields, ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert!(err.contains("also_sites") && err.contains("update"), "{err}");
}

#[test]
fn the_kind_the_vault_and_the_entry_are_checked_before_the_card() {
    let s = store();
    let err = check(&s, &ImportRequest { kind: "passport-photo".into(), ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert!(err.contains("api-key"), "the answer lists the kinds: {err}");
    let err = check(&s, &ImportRequest { label: "  ".into(), ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert!(err.contains("label"), "{err}");
    let err = check(&s, &ImportRequest { vault: Some("nowhere".into()), ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert!(!err.is_empty());
    let err = check(&s, &ImportRequest { id: Some("api-key-nothing".into()), ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert_eq!(err, "no entry api-key-nothing");
}

#[test]
fn an_agent_can_import_only_into_a_vault_it_may_use_and_replace_only_an_entry_there() {
    let s = store();
    let closed = vaults::create(&s, "Closed", VaultAgents::None).unwrap();
    let open = vaults::create(&s, "Staging", VaultAgents::Named(vec!["builder".into()])).unwrap();
    let theirs = create_in(&s, NewEntry { kind: "api-key".into(), label: "Theirs".into(), fields: Default::default(), tags: vec![], parts: seal::Parts([("value".to_string(), "x".to_string())].into()) }, &closed.id).unwrap();

    let into_closed = ImportRequest { vault: Some(closed.id.clone()), ..request(source("staging/db", None)) };
    assert!(check(&s, &into_closed, "builder").is_err(), "a Vault closed to the agent is not a place to import into");
    let p = check(&s, &ImportRequest { vault: Some("Staging".into()), ..request(source("staging/db", None)) }, "builder").unwrap();
    assert_eq!((p.vault_name.as_str(), p.label()), ("Staging", "Staging database"));
    assert!(matches!(&p.target, Target::New { vault_id, .. } if *vault_id == open.id));

    let replace = ImportRequest { id: Some(theirs.clone()), kind: String::new(), ..request(source("staging/db", None)) };
    assert_eq!(check(&s, &replace, "builder").unwrap_err(), format!("no entry {theirs}"), "an entry in a closed Vault does not exist for the agent");
}

#[test]
fn replacing_names_the_entry_and_refuses_another_kind() {
    let s = store();
    let id = create_in(&s, NewEntry { kind: "api-key".into(), label: "Stripe".into(), fields: Default::default(), tags: vec![], parts: seal::Parts([("value".to_string(), "old".to_string())].into()) }, "personal").unwrap();
    let p = check(&s, &ImportRequest { id: Some(id.clone()), kind: String::new(), label: String::new(), ..request(source("staging/db", None)) }, "builder").unwrap();
    assert_eq!((p.entry_id(), p.label(), p.kind()), (id.as_str(), "Stripe", "api-key"));
    let err = check(&s, &ImportRequest { id: Some(id), kind: "login".into(), ..request(source("staging/db", None)) }, "builder").unwrap_err();
    assert!(err.contains("api-key"), "{err}");
}

#[tokio::test]
async fn the_cli_is_asked_for_the_one_secret_and_a_native_agent_uses_the_hosts_profile() {
    let fake = Fake::ok(plain_secret());
    let src = Source { profile: Some("work-read".into()), ..source("staging/db", None) };
    let got = read_secret(&fake, &src, Via::Host).await.unwrap();
    assert_eq!(got.as_str(), VALUE);
    let seen = fake.seen.lock().unwrap();
    let args = &seen[0].1;
    assert!(args.iter().any(|a| a == "staging/db"), "the one secret is named as an argument of its own: {args:?}");
    assert_eq!(args.iter().filter(|a| a.as_str() == "staging/db").count(), 1);
    assert!(args.windows(2).any(|w| w == ["--region", "eu-west-1"]) && args.windows(2).any(|w| w == ["--profile", "work-read"]));
    assert!(!seen[0].2.iter().any(|(k, _)| k == "AWS_SECRET_ACCESS_KEY"), "the host's own setup is used, no keys are added");
}

#[tokio::test]
async fn a_container_agent_reads_with_the_session_it_was_minted_and_never_a_profile() {
    let fake = Fake::ok(plain_secret());
    let minted = crate::identity::aws_broker::mint::parse_process_json(crate::identity::aws_broker::mint::tests::creds_json(60).as_bytes(), crate::identity::aws_broker::mint::tests::now()).unwrap();
    let src = Source { profile: Some("read".into()), ..source("staging/db", None) };
    read_secret(&fake, &src, Via::Session(&minted)).await.unwrap();
    let seen = fake.seen.lock().unwrap();
    assert!(!seen[0].1.iter().any(|a| a == "--profile"), "the grant is the session, not a profile on this computer");
    let env: Vec<&str> = seen[0].2.iter().map(|(k, _)| k.as_str()).collect();
    assert!(env.contains(&"AWS_ACCESS_KEY_ID") && env.contains(&"AWS_SECRET_ACCESS_KEY") && env.contains(&"AWS_SESSION_TOKEN"));
}

#[tokio::test]
async fn the_cli_is_told_to_write_utf8_whoever_it_reads_as() {
    // On Windows the CLI (Python) writes in the console's code page and fails on a character outside it, in any field of
    // the secret. The child's environment is an allowlist, so the import sets UTF-8 itself, for a native and a container agent.
    let minted = crate::identity::aws_broker::mint::parse_process_json(crate::identity::aws_broker::mint::tests::creds_json(60).as_bytes(), crate::identity::aws_broker::mint::tests::now()).unwrap();
    for via in [Via::Host, Via::Session(&minted)] {
        let fake = Fake::ok(plain_secret());
        read_secret(&fake, &source("staging/db", None), via).await.unwrap();
        let seen = fake.seen.lock().unwrap();
        let env = &seen[0].2;
        assert!(env.iter().any(|(k, v)| k == "PYTHONUTF8" && v == "1"), "{env:?}");
        assert!(env.iter().any(|(k, v)| k == "PYTHONIOENCODING" && v == "utf-8"), "{env:?}");
    }
}

#[tokio::test]
async fn a_secret_with_non_ascii_names_and_values_in_sibling_fields_imports_the_one_key() {
    let s = store();
    // What the CLI prints once it writes UTF-8: made-up names and notes outside the Windows console's code page.
    let body = format!(r#"{{"clé.société":"naïve café 中文 🔑","заметка":"тест","db":{{"password":"{VALUE}"}}}}"#);
    let secret = serde_json::to_string(&body).unwrap();
    assert!(!secret.is_ascii());
    let plan = plan(&s, &request(source("staging/unicode-names", Some("db.password"))));
    let done = perform(&s, &Fake::ok(secret), &plan, Via::Host, "builder").await.unwrap();
    assert_eq!(reveal(&s, &done.id, "value", "revealed").unwrap().as_str(), VALUE);
    nothing_leaked(&s, &[&serde_json::to_string(&done).unwrap()]);
}

#[tokio::test]
async fn a_python_encoding_failure_is_one_line_with_no_value_in_it() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db", None)));
    let stderr = "\n'charmap' codec can't encode characters in position 29-30: character maps to <undefined>\n".to_string();
    let fake = Fake::answering(Ok(RunOutput { success: false, stdout: VALUE.as_bytes().to_vec(), stderr }));
    let err = perform(&s, &fake, &plan, Via::Host, "builder").await.unwrap_err();
    assert!(err.starts_with("AWS said: 'charmap' codec"), "{err}");
    assert!(!err.contains(VALUE), "{err}");
}

#[test]
fn a_key_picks_a_string_or_a_number_and_nothing_else() {
    let whole = Zeroizing::new(format!(r#"{{"db":{{"password":"{VALUE}","port":5432,"tags":["a"]}}}}"#));
    assert_eq!(pick(whole.clone(), Some("db.password")).unwrap().as_str(), VALUE);
    assert_eq!(pick(whole.clone(), Some("db.port")).unwrap().as_str(), "5432");
    assert!(pick(whole.clone(), Some("db.tags")).unwrap_err().contains("not a string or a number"));
    assert!(pick(whole.clone(), Some("db")).unwrap_err().contains("not a string or a number"));
    assert!(pick(whole.clone(), Some("db.nope")).unwrap_err().contains("no key db.nope"));
    assert!(pick(Zeroizing::new("plain text".into()), Some("a")).unwrap_err().contains("isn't JSON"));
    assert_eq!(pick(Zeroizing::new("plain text".into()), None).unwrap().as_str(), "plain text");
    assert!(pick(Zeroizing::new("  ".into()), None).unwrap_err().contains("empty"));
    for err in [pick(whole.clone(), Some("db.tags")).unwrap_err(), pick(whole, Some("db.nope")).unwrap_err()] {
        assert!(!err.contains(VALUE), "{err}");
    }
}

#[tokio::test]
async fn an_import_makes_an_entry_and_answers_with_ids_never_the_value() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db-creds", Some("db.password"))));
    let fake = Fake::ok(json_secret());
    let done = perform(&s, &fake, &plan, Via::Host, "builder").await.unwrap();
    assert_eq!((done.label.as_str(), done.vault.as_str()), ("Staging database", "Personal"));
    let answer = serde_json::to_string(&done).unwrap();

    assert_eq!(reveal(&s, &done.id, "value", "revealed").unwrap().as_str(), VALUE, "the secret's field is the entry's main value");
    let history = history::history_for(&s, &done.id, Asker::Person, 10).unwrap();
    let imported = history.iter().find(|r| r.action == IMPORTED).expect("an imported line");
    assert_eq!((imported.actor.as_str(), imported.target.as_str(), imported.outcome.as_str()), ("agent:builder", "aws-secret:staging/db-creds#db.password", "done"));
    assert_eq!((imported.reason.as_str(), imported.version, imported.refs.as_slice()), (REASON, 1, ["task 28071".to_string()].as_slice()));
    nothing_leaked(&s, &[&answer, &format!("{imported:?}")]);
}

#[tokio::test]
async fn an_import_with_an_id_replaces_the_value_and_keeps_the_old_one_as_a_version() {
    let s = store();
    let id = create_in(&s, NewEntry { kind: "api-key".into(), label: "Stripe".into(), fields: Default::default(), tags: vec![], parts: seal::Parts([("value".to_string(), "the-old-value-77".to_string())].into()) }, "personal").unwrap();
    let req = ImportRequest { id: Some(id.clone()), kind: String::new(), label: String::new(), ..request(source("staging/db", None)) };
    let plan = plan(&s, &req);
    let done = perform(&s, &Fake::ok(plain_secret()), &plan, Via::Host, "builder").await.unwrap();
    assert_eq!((done.id.as_str(), done.label.as_str()), (id.as_str(), "Stripe"));

    assert_eq!(reveal(&s, &id, "value", "revealed").unwrap().as_str(), VALUE);
    let kept = versions::list(&s, &id).unwrap();
    assert_eq!(kept.len(), 1, "the value it replaced is kept");
    assert_eq!((kept[0].replaced_by.as_str(), kept[0].how.as_str(), kept[0].state.as_str()), ("builder", IMPORTED, "previous"));
    let history = history::history_for(&s, &id, Asker::Person, 10).unwrap();
    let line = history.iter().find(|r| r.action == IMPORTED).unwrap();
    assert_eq!(line.version, 2, "an import is the next version of the value");
    nothing_leaked(&s, &[&serde_json::to_string(&done).unwrap(), &format!("{kept:?}")]);
}

#[tokio::test]
async fn a_refusal_from_aws_says_why_stores_nothing_and_holds_no_value() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db", None)));
    let account = "7".repeat(12);
    let denied = format!("An error occurred (AccessDeniedException) when calling the GetSecretValue operation: User: {account}/x/y is not authorized to perform that action");
    let err = perform(&s, &Fake::failing(&denied), &plan, Via::Host, "builder").await.unwrap_err();
    assert_eq!(err, "AWS refused: this identity can't read that secret");
    assert!(!err.contains(&account));
    let err = perform(&s, &Fake::failing("An error occurred (ResourceNotFoundException) when calling the GetSecretValue operation: Secrets Manager can't find the specified secret."), &plan, Via::Host, "builder").await.unwrap_err();
    assert!(err.contains("no secret by that id"), "{err}");
    let err = perform(&s, &Fake::failing("Error when retrieving token from sso: Token has expired and refresh failed"), &plan, Via::Host, "builder").await.unwrap_err();
    assert!(err.contains("aws sso login"), "{err}");
    assert!(s.vault_count().unwrap() == 0, "nothing was stored");
}

#[tokio::test]
async fn an_unknown_failure_shows_one_cleaned_line_and_never_the_cli_output() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db", None)));
    let account = "7".repeat(12);
    let stderr = format!("\nsomething odd for account {account} happened\nsecond line");
    let fake = Fake::answering(Ok(RunOutput { success: false, stdout: VALUE.as_bytes().to_vec(), stderr }));
    let err = perform(&s, &fake, &plan, Via::Host, "builder").await.unwrap_err();
    assert_eq!(err, "AWS said: something odd for account … happened");
    assert!(!err.contains(VALUE));
    // A success that is not a secret's text is not echoed either.
    let junk = Fake::ok(format!("{VALUE} is not json"));
    let err = perform(&s, &junk, &plan, Via::Host, "builder").await.unwrap_err();
    assert!(!err.contains(VALUE), "{err}");
    nothing_leaked(&s, &[&err]);
}

#[tokio::test]
async fn a_binary_secret_a_missing_cli_and_a_timeout_each_say_so() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db", None)));
    let err = perform(&s, &Fake::ok("null".into()), &plan, Via::Host, "builder").await.unwrap_err();
    assert!(err.contains("binary"), "{err}");
    let no_cli = Fake { which: None, ..Fake::ok(plain_secret()) };
    assert!(perform(&s, &no_cli, &plan, Via::Host, "builder").await.unwrap_err().contains("no AWS CLI"));
    let slow = Fake::answering(Err(RunError::TimedOut));
    assert!(perform(&s, &slow, &plan, Via::Host, "builder").await.unwrap_err().contains("too long"));
    assert_eq!(s.vault_count().unwrap(), 0);
}

#[test]
fn a_denied_import_is_a_line_with_the_reason_and_no_value() {
    let s = store();
    let plan = plan(&s, &request(source("staging/db", None)));
    note(&s, &plan, "", plan.label(), "builder", "denied");
    let all = rows(&s);
    let line = all.last().unwrap();
    assert_eq!((line.action.as_str(), line.outcome.as_str(), line.reason.as_str(), line.target.as_str()), (IMPORTED, "denied", REASON, "aws-secret:staging/db"));
    assert_eq!(line.version, 0, "a denied import set no value");
}

fn grants(text: &str) -> Result<Option<Arc<Policy>>, String> {
    Policy::parse(text).map(|p| Some(Arc::new(p)))
}

const POLICY: &str = r#"{ "version": 1, "grants": {
    "read": { "tier": "read", "mint": { "kind": "host_profile", "profile": "work" }, "agents": ["builder"] },
    "off": { "tier": "read", "mint": { "kind": "host_profile", "profile": "work" }, "agents": ["builder"], "disabled": true },
    "other": { "tier": "read", "mint": { "kind": "host_profile", "profile": "work" }, "agents": ["someone-else"] }
} }"#;

#[test]
fn a_container_agent_needs_a_grant_that_is_on_and_open_to_it() {
    let p = grants(POLICY);
    assert!(check_grant(&p, Some("read"), "builder").is_ok());
    assert!(check_grant(&p, None, "builder").unwrap_err().contains("source.profile"));
    assert!(check_grant(&p, Some("nope"), "builder").unwrap_err().contains("No AWS grant named 'nope'"));
    assert!(check_grant(&p, Some("off"), "builder").unwrap_err().contains("switched off"));
    assert!(check_grant(&p, Some("other"), "builder").unwrap_err().contains("isn't open to you"));
    assert!(check_grant(&Ok(None), Some("read"), "builder").unwrap_err().contains("isn't shared"));
    assert!(check_grant(&Err("bad".into()), Some("read"), "builder").unwrap_err().contains("doesn't parse"));
}

#[test]
fn a_replaced_secret_beside_a_share_removal_leaves_the_share_removed() {
    use crate::backend::vault::shares;
    const AGENT: &str = "uid-pulp-0001";
    let s = store();
    for round in 0..40 {
        let fields = [("username", "alex".to_string()), ("site", format!("https://race{round}.example.com"))].map(|(k, v)| (k.to_string(), v)).into();
        let entry = NewEntry { kind: "login".into(), label: "Intranet".into(), fields, tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) };
        let id = create_in(&s, entry, "personal").unwrap();
        shares::add(&s, &id, AGENT).unwrap();
        let created = s.vault_get(&id).unwrap().unwrap().created_at;
        std::thread::scope(|t| {
            let w = t.spawn(|| {
                // Written, or refused because the entry changed meanwhile: never a write that brings the share back.
                let _ = replace_main(&s, &id, created, "password", &Zeroizing::new(format!("pw-{round}")), "builder");
            });
            let r = t.spawn(|| shares::remove(&s, &id, AGENT));
            w.join().unwrap();
            assert!(r.join().unwrap().unwrap(), "round {round}: the share was there to remove");
        });
        let row = s.vault_get(&id).unwrap().unwrap();
        assert!(!shares::listed(&crate::backend::vault::signins::fields_of(&row)).contains(&AGENT.to_string()), "round {round}: the removed share came back");
    }
    // On its own the replacement is written, so the race above is a real one.
    let id = create_in(&s, NewEntry { kind: "login".into(), label: "Alone".into(), fields: [("site".to_string(), "https://alone.example.com".to_string())].into(), tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) }, "personal").unwrap();
    let created = s.vault_get(&id).unwrap().unwrap().created_at;
    replace_main(&s, &id, created, "password", &Zeroizing::new("pw-new".to_string()), "builder").unwrap();
}

#[test]
fn a_refused_login_is_offered_again_once_an_import_replaces_its_password() {
    use crate::backend::vault::signins;
    let s = store();
    let fields = [("site".to_string(), "https://intranet.example.com".to_string())].into();
    let entry = NewEntry { kind: "login".into(), label: "Intranet".into(), fields, tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) };
    let id = create_in(&s, entry, "personal").unwrap();
    signins::refused_by_id(&s, &id, "https://intranet.example.com").unwrap();
    let row = || s.vault_get(&id).unwrap().unwrap();
    let import = |value: &str| replace_main(&s, &id, row().created_at, "password", &Zeroizing::new(value.to_string()), "builder").unwrap();
    import("pw");
    assert!(row().tags.contains(signins::REFUSED), "the same password again is still the refused one");
    import("pw-new");
    assert!(!row().tags.contains(signins::REFUSED));
}


fn login_secret() -> String {
    serde_json::to_string(&format!(r#"{{"creds":{{"user":" {USER} ","password":"{VALUE}"}},"empty":{{"user":" "}},"list":["a"]}}"#)).unwrap()
}

fn login_request(key: &str, user_key: Option<&str>) -> ImportRequest {
    let mut src = source("staging/intranet", Some(key));
    src.user_key = user_key.map(String::from);
    ImportRequest { kind: "login".into(), label: "Intranet".into(), fields: [("site".to_string(), "https://intranet.example.com".to_string())].into(), ..request(src) }
}

#[tokio::test]
async fn a_login_import_takes_its_password_and_its_user_name_from_one_secret() {
    let s = store();
    let plan = plan(&s, &login_request("creds.password", Some("creds.user")));
    let cli = Fake::ok(login_secret());
    let done = perform(&s, &cli, &plan, Via::Host, "builder").await.unwrap();
    let row = s.vault_get(&done.id).unwrap().unwrap();
    let fields = crate::backend::vault::signins::fields_of(&row);
    assert_eq!(fields.get("username").map(String::as_str), Some(USER), "the user name is a plain field, trimmed");
    assert_eq!(fields.get("site"), None, "a site the agent chose is not set on a value another service gave");
    assert_eq!((done.held[0].field.as_str(), done.held[0].value.as_str()), ("site", "https://intranet.example.com"), "it is held for review");
    assert_eq!(reveal(&s, &done.id, "password", "revealed").unwrap().as_str(), VALUE, "the other key is the password");
    let answer = serde_json::to_string(&done).unwrap();
    let history = history::history_for(&s, &done.id, Asker::Person, 10).unwrap();
    let imported = history.iter().find(|r| r.action == IMPORTED).expect("an imported line");
    assert_eq!(imported.target, "aws-secret:staging/intranet#creds.password+creds.user", "the line names the secret and both keys");
    assert_eq!((imported.actor.as_str(), imported.reason.as_str()), ("agent:builder", REASON));
    nothing_leaked(&s, &[&answer, &format!("{imported:?}")]);
    assert!(!answer.contains(USER) && rows(&s).iter().all(|r| !format!("{r:?}").contains(USER)), "neither the user name is in the answer or a history row");
}

#[test]
fn the_two_key_rules_are_checked_before_the_person_is_asked() {
    let s = store();
    let refused = |req: ImportRequest| check(&s, &req, "builder").unwrap_err();
    let mut no_key = login_request("creds.password", Some("creds.user"));
    no_key.source.key = None;
    assert!(refused(no_key).contains("name key too"));
    assert!(refused(login_request("creds.password", Some("creds.password"))).contains("same field"));
    assert!(refused(login_request("creds.password", Some("a b"))).contains("user_key is the field"));
    assert!(refused(ImportRequest { kind: "api-key".into(), fields: Default::default(), ..login_request("creds.password", Some("creds.user")) }).contains("new login"));
    let existing = create_in(&s, NewEntry { kind: "login".into(), label: "Old".into(), fields: Default::default(), tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) }, "personal").unwrap();
    let replacing = ImportRequest { id: Some(existing), kind: String::new(), label: String::new(), ..login_request("creds.password", Some("creds.user")) };
    assert!(refused(replacing).contains("new login"), "a login's user name is only set when the login is made");
    let mut twice = login_request("creds.password", Some("creds.user"));
    twice.fields.insert("username".into(), "someone".into());
    assert!(refused(twice).contains("leave fields.username out"));
    let ok = plan(&s, &login_request("creds.password", Some("creds.user")));
    assert_eq!((ok.source.user_key.as_deref(), ok.share), (Some("creds.user"), false));
}

#[test]
fn a_share_is_asked_only_for_a_new_login_saved_for_an_exact_https_site() {
    let s = store();
    let share = |req: ImportRequest| ImportRequest { share: true, ..req };
    let refused = |req: ImportRequest| check(&s, &req, "builder").unwrap_err();
    assert!(check(&s, &share(login_request("creds.password", None)), "builder").unwrap().share, "a share needs no user_key");
    assert!(check(&s, &share(login_request("creds.password", Some("creds.user"))), "builder").unwrap().share);
    assert!(refused(share(ImportRequest { kind: "api-key".into(), ..request(source("staging/db", Some("a"))) })).contains("new login"));
    let mut no_site = login_request("creds.password", None);
    no_site.fields.clear();
    assert!(refused(share(no_site)).contains("saved for a site"));
    let site = |text: &str| {
        let mut r = login_request("creds.password", None);
        r.fields.insert("site".into(), text.into());
        share(r)
    };
    for bad in ["http://intranet.example.com", "https://intranet.example.com/login", "intranet.example.com", "https://intranet.example.com/"] {
        assert!(refused(site(bad)).contains("exact https origin"), "{bad}");
    }
    let mut realm = login_request("creds.password", None);
    realm.fields.insert("realm".into(), "Staging".into());
    assert!(refused(share(realm)).contains("can't be shared"));
}

#[tokio::test]
async fn a_key_that_is_missing_or_holds_no_text_refuses_the_whole_login_before_anything_is_written() {
    let s = store();
    for (key, user, said) in [
        ("creds.password", "creds.nobody", "no key creds.nobody"),
        ("creds.nobody", "creds.user", "no key creds.nobody"),
        ("creds.password", "list", "list is not a string or a number"),
        ("list", "creds.user", "list is not a string or a number"),
        ("creds.password", "empty.user", "empty.user is empty"),
    ] {
        let plan = plan(&s, &login_request(key, Some(user)));
        let err = perform(&s, &Fake::ok(login_secret()), &plan, Via::Host, "builder").await.unwrap_err();
        assert!(err.contains(said), "{key} / {user}: {err}");
        assert!(!err.contains(VALUE) && !err.contains(USER), "{err}");
    }
    let whole = Zeroizing::new("not json".to_string());
    assert!(pick_both(whole, Some("a"), Some("b")).unwrap_err().contains("isn't JSON"));
    assert!(s.vault_list().unwrap().is_empty(), "nothing was written");
}

#[tokio::test]
async fn an_imported_value_is_the_agents_and_unseen_until_the_person_has_looked() {
    let s = store();
    let plan = plan(&s, &request(source("staging/app", None)));
    let done = perform(&s, &Fake::ok(serde_json::to_string(VALUE).unwrap()), &plan, Via::Host, "builder").await.unwrap();
    let unseen = s.vault_unseen_get(&done.id).unwrap().expect("nobody was asked, so the value is marked");
    assert_eq!(unseen.by_agent, "builder");
    let mut next = crate::backend::vault::uses::UseRequest { entry_id: done.id.clone(), kind: "api-key".into(), offer_always: true, ..Default::default() };
    crate::backend::vault::agent_set::apply(&s, &mut next);
    assert!(!crate::backend::vault::uses::goes_ahead(&next) && !next.offer_always && next.set_by == "builder");
}
