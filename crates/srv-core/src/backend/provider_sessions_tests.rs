// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::backend::history::record::AgentRecords;
use crate::backend::continuity_segments::{record_end, record_session, record_start, EndReason, Rung, Start};

const UID: &str = "uid-prov";
const DEF: &str = "def-prov";
const SID1: &str = "aaaaaaaa-1111-2222-3333-444444444444";
const SID2: &str = "bbbbbbbb-1111-2222-3333-444444444444";

fn now() -> i64 {
    agentmux_common::time::now_ms()
}

struct Env {
    dir: tempfile::TempDir,
    fs: FileStore,
    roots: Roots,
    admit: Admission,
    leases: Arc<LeaseStore>,
    config: String,
    cwd: String,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        let config = shared.join("providers").join("claude");
        std::fs::create_dir_all(&config).unwrap();
        let cwd = dir.path().join("work").to_string_lossy().into_owned();
        let roots = Roots { shared: Some(shared), agentmux_home: Some(dir.path().to_path_buf()), attachments: Some(dir.path().join("attachments")), definitions: Some(dir.path().join("definitions")) };
        let leases = Arc::new(LeaseStore::open(&dir.path().join("registry")).unwrap());
        let admit = Admission::with_store(Arc::clone(&leases), std::time::Duration::from_secs(2));
        Self { dir, fs: FileStore::open_in_memory().unwrap(), roots, admit, leases, config: config.to_string_lossy().into_owned(), cwd }
    }

    fn start(&self, at: i64, sid: &str, config: &str) -> String {
        self.start_as("claude", at, sid, config)
    }

    fn start_as(&self, provider: &str, at: i64, sid: &str, config: &str) -> String {
        let s = Start {
            segment_id: String::new(),
            agent_uid: UID.to_string(),
            definition_id: Some(DEF.to_string()),
            provider: provider.to_string(),
            config_dir: Some(config.to_string()),
            provider_session_id: None,
            cwd: self.cwd.clone(),
            channel: "c".to_string(),
            agentmux_version: "v".to_string(),
            block_id: "b".to_string(),
            zone: Some(format!("agent:{DEF}:current")),
            byte_start: None,
            started_at_ms: at,
            continuity_rung: Rung::Native,
            predecessor_segment_id: None,
            lease_epoch: None,
            identity_key: None,
            forked_from: None,
        };
        let id = record_start(&self.fs, s).unwrap();
        record_session(&self.fs, UID, &id, sid, at).unwrap();
        id
    }

    fn end(&self, seg: &str, at: i64) {
        record_end(&self.fs, UID, seg, EndReason::Stopped, None, at).unwrap();
    }

    fn file(&self, sid: &str) -> std::path::PathBuf {
        crate::backend::session_backfill::session_file_path(&self.config, &self.cwd, sid).unwrap()
    }

    fn put(&self, sid: &str, text: &str) {
        let p = self.file(sid);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let line = json!({ "type": "user", "sessionId": sid, "uuid": "u", "message": { "role": "user", "content": text } });
        std::fs::write(p, format!("{line}\n")).unwrap();
    }

    fn store(&self, zone: &str, sid: &str, text: &str) {
        let line = json!({ "type": "user", "session_id": sid, "message": { "role": "user", "content": text } });
        FsZone { fs: &self.fs, zone }.append("output", format!("{line}\n").as_bytes()).unwrap();
    }

    fn ended(&self, policy: &Policy, at: i64) -> Vec<Ended> {
        ended_sessions(UID, &segs::segments(&self.fs, UID), &self.roots, policy, at)
    }
}

/// A Codex thread id (a UUIDv7: its first 48 bits are when it started, in unix ms).
fn codex_id(ms: i64) -> String {
    format!("{:08x}-{:04x}-7000-8000-000000000000", (ms >> 16) as u32, (ms & 0xffff) as u16)
}

/// Where Codex files the rollout of the thread that started at `ms`, under `home`:
/// `sessions/<year>/<month>/<day>/rollout-<time>-<id>.jsonl`.
fn codex_path(home: &std::path::Path, ms: i64) -> (String, std::path::PathBuf) {
    use chrono::TimeZone;
    let sid = codex_id(ms);
    let day = chrono::Local.timestamp_millis_opt(ms).single().unwrap();
    let dir = ["%Y", "%m", "%d"].iter().fold(home.join("sessions"), |p, f| p.join(day.format(f).to_string()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("rollout-{}-{sid}.jsonl", day.format("%Y-%m-%dT%H-%M-%S")));
    (sid, path)
}

impl Env {
    fn codex_home(&self) -> std::path::PathBuf {
        self.dir.path().join("shared").join("providers").join("codex")
    }

    fn codex_put(&self, ms: i64, text: &str) -> (String, std::path::PathBuf) {
        let (sid, path) = codex_path(&self.codex_home(), ms);
        std::fs::write(&path, text).unwrap();
        (sid, path)
    }

    fn codex_start(&self, at: i64, sid: &str) -> String {
        self.start_as("codex", at, sid, &self.codex_home().to_string_lossy())
    }

    fn provider_zone_bytes(&self, name: &str) -> Vec<u8> {
        FsZone { fs: &self.fs, zone: &format!("agent-uid:{UID}:provider") }.read_all(name).unwrap()
    }
}

/// Sets when `path` was last written, in ms since the epoch.
fn written_at(path: &std::path::Path, ms: i64) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms as u64)).unwrap();
}

/// Ten days on: a thread the agent left has been idle for the limit of 7 days by then, the one it is in (written five days
/// on, with [`written_at`]) has not.
fn ten_days_on() -> i64 {
    now() + 10 * DAY_MS
}

const ROLLOUT: &str = concat!(
    r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"echo C-marker"}}"#,
    "\n",
    r#"{"type":"response_item","payload":{"type":"function_call_output","output":"C-marker"}}"#,
    "\n"
);

#[test]
fn a_codex_session_the_agent_left_is_imported_whole_and_removed_and_the_current_one_stays() {
    let e = Env::new();
    let t = now();
    let (old, old_file) = e.codex_put(t - 5_000, ROLLOUT);
    let (cur, cur_file) = e.codex_put(t - 4_000, "the thread the agent is in\n");
    let a = e.codex_start(1_000, &old);
    e.end(&a, 2_000);
    e.codex_start(3_000, &cur);
    written_at(&cur_file, now() + 5 * DAY_MS);
    let r = sweep(&e.fs, &e.roots, &on(7), ten_days_on(), &e.admit);
    assert_eq!((r.agents, r.ended, r.removed_files, r.imported_files, r.failed), (1, 1, 1, 1, 0), "{r:?}");
    assert!(!old_file.exists() && cur_file.exists());
    assert_eq!(e.provider_zone_bytes(&format!("import/{old}/{old}.jsonl")), ROLLOUT.as_bytes(), "every record, the tool call and its output");
}

#[test]
fn a_codex_session_is_not_matched_against_the_store_so_what_the_store_holds_changes_nothing() {
    // The proof is the whole file read back, not a match: the same result with the conversation in the store or without.
    for in_store in [false, true] {
        let e = Env::new();
        let t = now();
        let (old, old_file) = e.codex_put(t - 5_000, ROLLOUT);
        let (cur, cur_file) = e.codex_put(t - 4_000, "current\n");
        let a = e.codex_start(1_000, &old);
        e.end(&a, 2_000);
        e.codex_start(3_000, &cur);
        written_at(&cur_file, now() + 5 * DAY_MS);
        if in_store {
            e.store(&format!("agent:{DEF}:current"), &old, "echo C-marker");
        }
        let r = sweep(&e.fs, &e.roots, &on(7), ten_days_on(), &e.admit);
        assert_eq!((r.removed_files, r.imported_files, r.imported_records, r.failed), (1, 1, 0, 0), "in_store={in_store}");
        assert!(!old_file.exists());
    }
}

#[test]
fn an_older_codex_thread_that_was_written_lately_is_not_ended_because_a_newer_one_began() {
    // A thread is recorded once, when first seen: an agent that went back to an older one added no segment, so the newest
    // segment is not proof that the older thread is never resumed. Its own writes are.
    let e = Env::new();
    let t = now();
    let (old, old_file) = e.codex_put(t - 5_000, ROLLOUT);
    let (cur, cur_file) = e.codex_put(t - 4_000, "newer thread\n");
    let a = e.codex_start(1_000, &old);
    e.end(&a, 2_000);
    e.codex_start(3_000, &cur);
    written_at(&old_file, t + 4 * DAY_MS);
    written_at(&cur_file, t + 5 * DAY_MS);
    assert!(e.ended(&on(7), ten_days_on()).is_empty(), "both were written within the last 7 days");
    written_at(&old_file, t);
    let ended = e.ended(&on(7), ten_days_on());
    assert_eq!(ended.iter().map(|x| (x.sid.clone(), x.reason)).collect::<Vec<_>>(), [(old, Reason::Replaced)]);
}

#[test]
fn the_newest_codex_session_is_kept_however_long_it_is_idle_and_ends_when_the_agent_is_deleted() {
    // The Codex controller resumes it on the next turn and cannot go on without its rollout.
    let e = Env::new();
    let (sid, file) = e.codex_put(now() - 1_000, ROLLOUT);
    e.codex_start(1_000, &sid);
    assert!(e.ended(&on(1), later()).is_empty(), "40 days idle, and still the thread the agent is in");
    let r = sweep(&e.fs, &e.roots, &on(1), later(), &e.admit);
    assert_eq!((r.ended, r.removed_files), (0, 0));
    assert!(file.exists());
    let defs = definitions(&e);
    defs.upsert(&definition(DEF)).unwrap();
    defs.retire(DEF).unwrap();
    let ended = e.ended(&on(7), later());
    assert_eq!(ended.iter().map(|x| (x.harness, x.reason, x.files.jsonl.clone())).collect::<Vec<_>>(), [(Harness::Codex, Reason::Deleted, file)]);
}

#[test]
fn a_codex_session_written_in_the_last_hour_or_in_a_home_agentmux_does_not_own_is_left_alone() {
    let e = Env::new();
    let t = now();
    let (old, _) = e.codex_put(t - 5_000, ROLLOUT);
    let (cur, _) = e.codex_put(t - 4_000, "current\n");
    let a = e.codex_start(1_000, &old);
    e.end(&a, 2_000);
    e.codex_start(3_000, &cur);
    assert!(e.ended(&on(7), t).is_empty(), "written a moment ago");
    // The same kind of session in a person's own home is never looked at.
    let own = tempfile::tempdir().unwrap();
    let theirs = own.path().join(".codex");
    let (sid, file) = codex_path(&theirs, t - 6_000);
    std::fs::write(&file, ROLLOUT).unwrap();
    let b = e.start_as("codex", 500, &sid, &theirs.to_string_lossy());
    e.end(&b, 600);
    let ended = e.ended(&on(7), later());
    assert!(ended.iter().all(|x| x.files.jsonl != file), "a home that is not agentmux's: {ended:?}");
}

#[test]
fn an_agent_that_holds_its_lease_keeps_its_codex_session_files_until_it_lets_go() {
    let e = Env::new();
    let t = now();
    let (old, old_file) = e.codex_put(t - 5_000, ROLLOUT);
    let (cur, cur_file) = e.codex_put(t - 4_000, "current\n");
    let a = e.codex_start(1_000, &old);
    e.end(&a, 2_000);
    e.codex_start(3_000, &cur);
    written_at(&cur_file, now() + 5 * DAY_MS);
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), ten_days_on(), &e.admit);
    assert_eq!((r.ended, r.removed_files, r.skipped, r.failed), (1, 0, 1, 0));
    assert!(old_file.exists());
    e.leases.release(&running).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), ten_days_on(), &e.admit);
    assert_eq!((r.removed_files, r.failed), (1, 0));
    assert!(!old_file.exists());
}

#[test]
fn a_claude_session_and_a_codex_session_of_one_agent_end_on_their_own() {
    // Each harness's newest session is the one the agent resumes: a later session of the other does not replace it.
    let e = Env::new();
    let (codex, codex_file) = e.codex_put(now() - 5_000, ROLLOUT);
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 1_500);
    e.codex_start(2_000, &codex);
    e.put(SID1, "the claude conversation");
    let ended = e.ended(&on(7), later());
    let by: Vec<_> = ended.iter().map(|x| (x.harness, x.reason)).collect();
    assert_eq!(by, [(Harness::Claude, Reason::Idle)], "the later Codex thread does not replace Claude's, and is itself kept: {ended:?}");
    assert!(codex_file.exists());
}

fn on(days: u32) -> Policy {
    Policy { enabled: true, idle_days: days }
}

fn later() -> i64 {
    now() + 40 * DAY_MS
}

#[test]
fn a_session_the_agent_left_ends_and_the_one_it_is_in_stays() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "old");
    e.put(SID2, "current");
    let ended = e.ended(&on(60), later());
    assert_eq!(ended.len(), 1);
    assert_eq!((ended[0].sid.as_str(), ended[0].reason), (SID1, Reason::Replaced));
}

#[test]
fn the_newest_session_ends_only_when_it_has_been_idle_long_enough() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.put(SID1, "idle");
    e.end(&a, 2_000);
    assert_eq!(e.ended(&on(7), later()).iter().map(|x| x.reason).collect::<Vec<_>>(), [Reason::Idle]);
    assert!(e.ended(&on(30), now() + 10 * DAY_MS).is_empty(), "not idle long enough for 30 days");
}

#[test]
fn a_file_written_in_the_last_hour_is_never_touched() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    let b = e.start(3_000, SID2, &e.config);
    e.end(&b, 4_000);
    e.put(SID1, "just now");
    assert!(e.ended(&on(7), now()).is_empty());
}

#[test]
fn a_session_in_a_home_agentmux_does_not_own_is_not_looked_at() {
    let e = Env::new();
    let own = e.dir.path().join("home").join(".claude").to_string_lossy().into_owned();
    let a = e.start(1_000, SID1, &own);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    let p = crate::backend::session_backfill::session_file_path(&own, &e.cwd, SID1).unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "a person's own session\n").unwrap();
    assert!(e.ended(&on(7), later()).is_empty());
    assert!(p.exists());
}

#[test]
fn the_policy_reads_its_settings_with_the_limits() {
    let m = |k: &str, v: serde_json::Value| HashMap::from([(k.to_string(), v)]);
    assert_eq!(Policy::from_extra(&HashMap::new()), Policy { enabled: true, idle_days: 7 });
    assert_eq!(Policy::from_extra(&m(KEY_IDLE_DAYS, json!(0))).idle_days, 1);
    assert_eq!(Policy::from_extra(&m(KEY_IDLE_DAYS, json!(99))).idle_days, 30);
    assert_eq!(Policy::from_extra(&m(KEY_IDLE_DAYS, json!(3.9))).idle_days, 3);
    assert_eq!(Policy::from_extra(&m(KEY_IDLE_DAYS, json!("soon"))).idle_days, 7);
    assert!(Policy::from_extra(&m(KEY_SWEEP, json!(true))).enabled);
    assert!(!Policy::from_extra(&m(KEY_SWEEP, json!(false))).enabled, "an explicit false turns it off");
    assert!(!Policy::from_extra(&m(KEY_SWEEP, json!("yes"))).enabled, "a mistyped value is off");
}

#[test]
fn a_sweep_that_is_not_enabled_removes_nothing() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "old");
    let off = Policy { enabled: false, idle_days: 7 };
    assert_eq!(sweep(&e.fs, &e.roots, &off, later(), &e.admit), Report::default());
    assert!(e.file(SID1).exists());
}

#[test]
fn a_sweep_reads_only_the_store_it_is_given_and_none_is_swept_without_a_global_store() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "old");
    // The per-channel store holds none of the segment logs: a sweep over it finds nothing to end.
    let channel = FileStore::open_in_memory().unwrap();
    assert_eq!(sweep(&channel, &e.roots, &on(7), later(), &e.admit), Report { agents: 0, ..Report::default() });
    assert!(e.file(SID1).exists());
    // No global store is installed in a unit test: the production entry point sweeps nothing.
    assert_eq!(sweep_global(&e.roots, &on(7), later(), None), None);
}

#[test]
fn a_sweep_removes_the_session_the_store_holds_and_keeps_the_current_one() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "kept in the store");
    e.put(SID2, "current");
    e.store(&format!("agent:{DEF}:current"), SID1, "kept in the store");
    let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
    assert_eq!((r.agents, r.ended, r.removed_files, r.imported_records, r.failed), (1, 1, 1, 0, 0));
    assert!(!e.file(SID1).exists() && e.file(SID2).exists());
}

/// Only a Claude session file (matched record by record) and a Codex rollout (imported whole and read back) have a proof,
/// so a session of any other harness is never swept: the file stays whatever the store holds, and a harness added later is
/// left alone until its own proof exists. One run per registered harness.
#[test]
fn a_session_of_a_harness_without_a_proof_is_never_swept() {
    let others: Vec<&str> = crate::backend::providers::all_providers().map(|p| p.id).filter(|id| !Harness::ALL.iter().any(|h| h.provider() == *id)).collect();
    assert!(others.len() >= 8, "every harness without a proof is in the registry: {others:?}");
    for id in others {
        let e = Env::new();
        let a = e.start_as(id, 1_000, SID1, &e.config);
        e.end(&a, 2_000);
        e.start_as(id, 3_000, SID2, &e.config);
        e.put(SID1, "the harness's own record of an ended session");
        e.put(SID2, "current");
        e.store(&format!("agent:{DEF}:current"), SID1, "the harness's own record of an ended session");
        assert!(e.ended(&on(7), later()).is_empty(), "{id}: its sessions are not looked at");
        let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
        assert_eq!((r.ended, r.removed_files, r.imported_records, r.failed), (0, 0, 0, 0), "{id}");
        assert!(e.file(SID1).exists() && e.file(SID2).exists(), "{id}: nothing was removed");
    }
}

#[test]
fn a_conversation_that_was_archived_still_proves_the_session() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "said before the archive");
    e.store(&format!("agent:{DEF}:archive:100"), SID1, "said before the archive");
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.removed_files, r.imported_records), (1, 0));
}

#[test]
fn what_the_store_lacks_is_imported_into_the_agents_own_zone_before_the_file_goes() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "only the provider has this");
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.removed_files, r.imported_records), (1, 1));
    let zone = provider_zone(UID).unwrap();
    let imported = FsZone { fs: &e.fs, zone: &zone }.read_all(&format!("import/{SID1}/{SID1}.jsonl")).unwrap();
    assert!(String::from_utf8(imported).unwrap().contains("only the provider has this"));
}

#[test]
fn an_agent_that_holds_its_lease_is_not_swept_and_is_once_it_lets_go() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "old");
    e.store(&format!("agent:{DEF}:current"), SID1, "old");
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.ended, r.removed_files, r.skipped, r.failed), (1, 0, 1, 0), "the agent is running: nothing removed, and not a failure");
    assert!(e.file(SID1).exists());
    e.leases.release(&running).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.removed_files, r.failed), (1, 0));
    assert!(!e.file(SID1).exists());
    // The sweep let go of the lease: the agent can start.
    assert!(e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).is_ok());
}

#[test]
fn a_held_lease_is_renewed_until_the_hold_is_dropped_and_loss_is_noticed() {
    let dir = tempfile::tempdir().unwrap();
    // A lease that lapses after a second, renewed every 25 ms by the hold: a stall of the renewing thread has to last
    // most of a second to lose it (at 300 ms and 50 ms a busy macOS runner did), and 1.5 lifetimes is already proof it
    // was renewed, since without renewal the lease is gone after one.
    let store = Arc::new(LeaseStore::open_with_ttl(dir.path(), 1000).unwrap());
    let admit = Admission::with_store(Arc::clone(&store), std::time::Duration::from_millis(25));
    let held = admit.hold(UID).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(store.claim(UID, &Arc::from("a-live-process"), "pane-1", None).is_err(), "still held a lifetime and a half later: it was renewed");
    assert!(held.still_held().is_ok());
    // Taken over (as it would be were the renewal to fail): the hold says so.
    store.release(&held.lease).unwrap();
    let other = store.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    assert!(held.still_held().is_err(), "ownership was lost");
    drop(held);
    assert!(store.renew(&other).is_ok(), "dropping the hold does not release a lease that is another's now");
}

#[test]
fn a_child_file_written_lately_keeps_the_session_from_ending() {
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, "old");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
    std::fs::OpenOptions::new().write(true).open(e.file(SID1)).unwrap().set_modified(old).unwrap();
    assert_eq!(e.ended(&on(7), now()).len(), 1, "an old session file ends the session");
    let folder = e.file(SID1).parent().unwrap().join(SID1).join("subagents");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("agent-1.jsonl"), "{}
").unwrap();
    assert!(e.ended(&on(7), now()).is_empty(), "a child file written just now keeps it");
}

fn text_cache(e: &Env, id_char: char) -> (String, std::path::PathBuf) {
    let id = id_char.to_string().repeat(64);
    let dir = e.dir.path().join("attachments/derived").join(&id[..2]);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.v1-e1568.text.txt"));
    std::fs::write(&path, "extracted").unwrap();
    (id, path)
}

fn told(path: &std::path::Path) -> String {
    format!("1. report.pdf [PDF; text version: {}]", path.display())
}

#[test]
fn the_text_a_session_was_told_of_goes_with_it_and_the_current_sessions_stays() {
    let e = Env::new();
    let (_, ended_text) = text_cache(&e, 'a');
    let (_, current_text) = text_cache(&e, 'b');
    let (_, other_text) = text_cache(&e, 'c');
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, &told(&ended_text));
    e.put(SID2, &told(&current_text));
    e.store(&format!("agent:{DEF}:current"), SID1, &told(&ended_text));
    let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
    assert_eq!((r.removed_files, r.removed_text_caches, r.failed), (1, 1, 0), "{r:?}");
    assert!(!ended_text.exists(), "its agent was told of it, and the session is gone");
    assert!(current_text.exists(), "the session the agent is in may still read it");
    assert!(other_text.exists(), "an attachment no ended session names is not touched");
}

#[test]
fn a_session_that_is_not_removed_keeps_the_text_it_named() {
    let e = Env::new();
    let (_, text) = text_cache(&e, 'a');
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, &told(&text));
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.skipped, r.removed_text_caches), (1, 0));
    assert!(text.exists());
    e.leases.release(&running).unwrap();
}

#[test]
fn a_text_cache_shared_with_a_session_that_is_still_there_stays() {
    let e = Env::new();
    let (_, shared) = text_cache(&e, 'a');
    let (_, alone) = text_cache(&e, 'b');
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    // The same document, so the same id, was given to the session that ended and to the one the agent is in.
    e.put(SID1, &format!("{} and {}", told(&shared), told(&alone)));
    e.put(SID2, &told(&shared));
    e.store(&format!("agent:{DEF}:current"), SID1, &format!("{} and {}", told(&shared), told(&alone)));
    let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
    assert_eq!((r.removed_files, r.removed_text_caches), (1, 1), "{r:?}");
    assert!(shared.exists(), "a session that was not ended holds a path to it");
    assert!(!alone.exists(), "only the ended session was told of this one");
}


#[test]
fn a_text_cache_stays_while_a_session_of_another_provider_cannot_be_checked_for_it() {
    let e = Env::new();
    let (_, shared) = text_cache(&e, 'a');
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.start(3_000, SID2, &e.config);
    e.put(SID1, &told(&shared));
    e.store(&format!("agent:{DEF}:current"), SID1, &told(&shared));
    // The same document was also given to a Codex session of this agent, whose file is not read here. It is the
    // session the agent is in now, so it is the one that would be resumed with the path in it.
    e.start_as("codex", 4_000, "cccccccc-1111-2222-3333-444444444444", &e.config);
    let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
    assert_eq!((r.removed_files, r.removed_text_caches), (1, 0), "{r:?}");
    assert!(shared.exists(), "a path in another provider's session would point at nothing");
}

#[test]
fn a_later_session_of_another_harness_does_not_make_claudes_session_a_replaced_one() {
    // The harness records its sessions in the agent's log; Claude's newest session is still the one the agent resumes.
    let e = Env::new();
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.put(SID1, "the conversation");
    e.store(&format!("agent:{DEF}:current"), SID1, "the conversation");
    e.start_as("codex", 3_000, "cccccccc-1111-2222-3333-444444444444", &e.config);
    let ended = e.ended(&on(7), later());
    assert_eq!(ended.iter().map(|x| x.reason).collect::<Vec<_>>(), [Reason::Idle], "idle, not replaced by a session it was never resumed into");
}

#[test]
fn a_text_cache_is_not_kept_for_an_older_session_of_another_provider_that_the_agent_has_left() {
    // A harness other than Claude records its sessions too, and an agent that moved on from one never resumes it: only the
    // session the agent is in keeps the caches of the store, or the first Codex session ever run would keep them all.
    let e = Env::new();
    let (_, shared) = text_cache(&e, 'a');
    let a = e.start(1_000, SID1, &e.config);
    e.end(&a, 2_000);
    e.put(SID1, &told(&shared));
    e.store(&format!("agent:{DEF}:current"), SID1, &told(&shared));
    e.start_as("codex", 2_500, "cccccccc-1111-2222-3333-444444444444", &e.config);
    e.start(3_000, SID2, &e.config);
    let r = sweep(&e.fs, &e.roots, &on(60), later(), &e.admit);
    assert_eq!((r.removed_files, r.removed_text_caches), (1, 1), "{r:?}");
    assert!(!shared.exists(), "no session the agent could resume names it");
}

#[test]
fn a_session_whose_segment_never_ended_is_swept_once_idle_and_not_while_the_agent_holds_its_lease() {
    // A crash, a kill or a power loss writes no end event: the newest segment stays open for good.
    let e = Env::new();
    e.start(1_000, SID1, &e.config);
    e.put(SID1, "left open by a crash");
    e.store(&format!("agent:{DEF}:current"), SID1, "left open by a crash");
    assert_eq!(e.ended(&on(7), later()).iter().map(|x| x.reason).collect::<Vec<_>>(), [Reason::Idle]);
    assert!(e.ended(&on(7), now() + 2 * DAY_MS).is_empty(), "not idle long enough");
    // An agent that runs holds its lease: nothing is removed, and it is not a failure.
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.ended, r.removed_files, r.skipped, r.failed), (1, 0, 1, 0));
    assert!(e.file(SID1).exists());
    e.leases.release(&running).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), later(), &e.admit);
    assert_eq!((r.removed_files, r.failed), (1, 0));
    assert!(!e.file(SID1).exists());
}

fn definitions(e: &Env) -> crate::registry::DefinitionStore {
    crate::registry::DefinitionStore::open(e.dir.path().join("definitions")).unwrap()
}

fn definition(id: &str) -> crate::registry::DefinitionRecord {
    crate::registry::DefinitionRecord {
        schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA,
        data: crate::registry::DefinitionRecordV1 { id: id.to_string(), name: "Prov".to_string(), ..Default::default() },
    }
}

#[test]
fn a_deleted_agents_newest_session_ends_at_once_and_a_live_agents_does_not() {
    let e = Env::new();
    let defs = definitions(&e);
    defs.upsert(&definition(DEF)).unwrap();
    e.start(1_000, SID1, &e.config);
    e.put(SID1, "the agent's only session");
    // Written two days ago by the clock below: far short of the idle limit.
    let at = now() + 2 * DAY_MS;
    assert!(e.ended(&on(7), at).is_empty(), "a live agent's newest session is not ended before the idle limit");
    defs.retire(DEF).unwrap();
    assert_eq!(e.ended(&on(7), at).iter().map(|x| x.reason).collect::<Vec<_>>(), [Reason::Deleted]);
    // Brought back, it is live again.
    defs.unretire(DEF).unwrap();
    assert!(e.ended(&on(7), at).is_empty());
}

#[test]
fn an_agent_with_no_record_in_the_definitions_is_not_taken_for_deleted() {
    // "Not in the global definitions" is not enough: a definition can live only in a channel's own store.
    let e = Env::new();
    let _ = definitions(&e);
    e.start(1_000, SID1, &e.config);
    e.put(SID1, "newest");
    assert!(e.ended(&on(7), now() + 2 * DAY_MS).is_empty());
    let none = Roots { shared: None, agentmux_home: None, attachments: None, definitions: None };
    assert!(!none.agent_deleted(DEF));
}

#[test]
fn the_sweep_removes_a_deleted_agents_session_after_the_proof_and_still_imports_what_the_store_lacks() {
    let e = Env::new();
    let defs = definitions(&e);
    defs.upsert(&definition(DEF)).unwrap();
    e.start(1_000, SID1, &e.config);
    e.put(SID1, "only in the provider file");
    defs.retire(DEF).unwrap();
    let r = sweep(&e.fs, &e.roots, &on(7), now() + 2 * DAY_MS, &e.admit);
    assert_eq!((r.ended, r.removed_files, r.failed), (1, 1, 0));
    assert!(r.imported_records > 0, "what the store lacked is kept in the agent's own zone");
    assert!(!e.file(SID1).exists());
}

fn orphan_sweep(e: &Env, days: u32, at: i64) -> Report {
    let records = AgentRecords::new(None);
    orphans::sweep_orphans(&e.fs, &e.roots, &on(days), at, &e.admit, &records)
}

#[test]
fn a_session_file_no_segment_names_is_ended_when_the_store_says_whose_it_is() {
    let e = Env::new();
    e.put(SID1, "from before the segment log");
    e.put(SID2, "the agent's newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "from before the segment log");
    e.store(&zone, SID2, "the agent's newest");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.orphans, r.unattributed, r.ambiguous, r.ended, r.removed_files, r.failed), (2, 0, 0, 2, 2, 0));
    assert!(!e.file(SID1).exists() && !e.file(SID2).exists(), "idle for the limit: both end");
}

#[test]
fn the_newest_session_of_an_agent_waits_for_the_idle_limit_and_an_older_one_does_not() {
    let e = Env::new();
    e.put(SID1, "older");
    e.put(SID2, "newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    let r = orphan_sweep(&e, 7, now() + 2 * DAY_MS);
    assert_eq!((r.orphans, r.removed_files, r.failed), (2, 1, 0));
    assert!(!e.file(SID1).exists(), "the older session ended");
    assert!(e.file(SID2).exists(), "the newest is the one the agent may be in: it waits for the idle limit");
}

#[test]
fn a_session_file_the_store_holds_no_line_of_is_left_alone_and_counted() {
    let e = Env::new();
    e.put(SID1, "nobody's");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.orphans, r.unattributed, r.ended, r.removed_files, r.imported_records), (1, 1, 0, 0, 0));
    assert!(e.file(SID1).exists());
}

#[test]
fn a_session_two_agents_hold_is_left_alone_and_counted() {
    // A fork copies its parent's lines: whose file it is cannot be told from the store.
    let e = Env::new();
    e.put(SID1, "shared by a fork");
    e.put(SID2, "newer");
    e.store(&format!("agent:{DEF}:current"), SID1, "shared by a fork");
    e.store(&format!("agent:{DEF}:current"), SID2, "newer");
    e.store("agent:def-fork:current", SID1, "shared by a fork");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.ambiguous, r.removed_files), (1, 1), "only the session one agent holds ends");
    assert!(e.file(SID1).exists() && !e.file(SID2).exists());
}

#[test]
fn a_session_a_segment_names_is_not_an_orphan() {
    let e = Env::new();
    e.start(1_000, SID1, &e.config);
    e.put(SID1, "named");
    e.store(&format!("agent:{DEF}:current"), SID1, "named");
    assert_eq!(orphan_sweep(&e, 7, later()).orphans, 0);
}

#[test]
fn an_orphan_of_an_agent_that_runs_is_not_removed_and_a_switch_that_is_off_reads_nothing() {
    let e = Env::new();
    e.put(SID1, "older");
    e.put(SID2, "newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    let running = e.leases.claim(DEF, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.removed_files, r.skipped, r.failed), (0, 2, 0));
    assert!(e.file(SID1).exists());
    e.leases.release(&running).unwrap();
    let off = Policy { enabled: false, idle_days: 7 };
    let records = AgentRecords::new(None);
    assert_eq!(orphans::sweep_orphans(&e.fs, &e.roots, &off, later(), &e.admit, &records), Report::default());
    assert!(e.file(SID1).exists());
}

#[test]
fn a_file_in_a_home_agentmux_does_not_own_is_not_an_orphan() {
    let e = Env::new();
    let own = e.dir.path().join("person").join(".claude").join("projects").join("p");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join(format!("{SID1}.jsonl")), "{}\n").unwrap();
    e.store(&format!("agent:{DEF}:current"), SID1, "held");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.orphans, r.removed_files), (0, 0));
    assert!(own.join(format!("{SID1}.jsonl")).exists());
}

/// A segment of the agent `uid`, started from the definition `DEF`, in the session `sid`.
fn start_as(e: &Env, uid: &str, at: i64, sid: &str) {
    let s = Start {
        segment_id: String::new(),
        agent_uid: uid.to_string(),
        definition_id: Some(DEF.to_string()),
        provider: "claude".to_string(),
        config_dir: Some(e.config.clone()),
        provider_session_id: None,
        cwd: e.cwd.clone(),
        channel: "c".to_string(),
        agentmux_version: "v".to_string(),
        block_id: "b".to_string(),
        zone: Some(format!("agent:{DEF}:current")),
        byte_start: None,
        started_at_ms: at,
        continuity_rung: Rung::Native,
        predecessor_segment_id: None,
        lease_epoch: None,
        identity_key: None,
        forked_from: None,
    };
    let id = record_start(&e.fs, s).unwrap();
    record_session(&e.fs, uid, &id, sid, at).unwrap();
}

fn zone_has_files(e: &Env, zone: &str) -> bool {
    e.fs.zone_ids_with_prefix(zone).unwrap().iter().any(|z| z == zone)
}

#[test]
fn an_orphan_is_ended_under_the_uid_of_the_agent_that_ran_the_definition_not_the_definitions_id() {
    // An agent launched from a template has its own uid; its lease and its provider zone are keyed by it.
    let e = Env::new();
    start_as(&e, UID, 1_000, SID2);
    e.put(SID1, "only in the file");
    e.put(SID2, "newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "not what the file holds");
    e.store(&zone, SID2, "newest");
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None).unwrap();
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.removed_files, r.skipped), (0, 1), "the agent's own lease is looked at");
    assert!(e.file(SID1).exists());
    e.leases.release(&running).unwrap();
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.removed_files, r.failed), (1, 0));
    assert!(r.imported_records > 0);
    assert!(zone_has_files(&e, &format!("agent-uid:{UID}:provider")), "imported into the agent's own provider zone");
    assert!(!zone_has_files(&e, &format!("agent-uid:{DEF}:provider")));
}

#[test]
fn an_orphan_of_a_definition_two_agents_ran_has_no_single_owner_and_is_left_alone() {
    let e = Env::new();
    start_as(&e, UID, 1_000, SID2);
    start_as(&e, "uid-other", 2_000, "cccccccc-1111-2222-3333-444444444444");
    e.put(SID1, "older");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.ambiguous, r.removed_files), (1, 0));
    assert!(e.file(SID1).exists());
}

#[test]
fn when_a_zone_cannot_be_read_no_owner_is_proven_and_the_orphans_are_left() {
    let e = Env::new();
    e.put(SID1, "older");
    e.put(SID2, "newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    // Another agent's zone, found corrupt: it may hold a session of the first too.
    e.store("agent:def-unreadable:current", SID2, "newest");
    crate::backend::transcript::damage::note_corrupt_text("agent:def-unreadable:current", "test", "database disk image is malformed");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.orphans, r.ambiguous, r.removed_files), (2, 2, 0));
    assert!(e.file(SID1).exists() && e.file(SID2).exists());
}

#[test]
fn an_unreadable_segment_log_leaves_every_orphan_alone() {
    // A template-launched agent whose log cannot be read would show no uid: nothing is then proven about whose
    // a file is, so nothing is removed (a control with a readable log removes the older session).
    let e = Env::new();
    e.put(SID1, "older");
    e.put(SID2, "newest");
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    e.fs.make_file("agent-uid:uid-damaged:segments", "segments.jsonl", FileMeta::default(), FileOpts::default()).unwrap();
    e.fs.append_data("agent-uid:uid-damaged:segments", "segments.jsonl", b"{\"event\":\"start\",\"trunc\n").unwrap();
    let r = orphan_sweep(&e, 7, later());
    assert_eq!(r.removed_files, 0);
    assert!(e.file(SID1).exists() && e.file(SID2).exists());
    e.fs.delete_zone("agent-uid:uid-damaged:segments").unwrap();
    assert_eq!(orphan_sweep(&e, 7, later()).removed_files, 2);
}

const SID3: &str = "cccccccc-1111-2222-3333-444444444444";
const SID4: &str = "dddddddd-1111-2222-3333-444444444444";

fn report(e: &Env, days: u32, at: i64) -> Vec<orphans::Line> {
    let records = AgentRecords::new(None);
    orphans::report_orphans(&e.fs, &e.roots, days, at, &records).unwrap()
}

fn why(lines: &[orphans::Line], sid: &str) -> &'static str {
    lines.iter().find(|l| l.sid == sid).unwrap().why
}

/// A second record in the provider's file that the store does not hold.
fn put_more(e: &Env, sid: &str, text: &str) {
    use std::io::Write;
    let line = json!({ "type": "user", "sessionId": sid, "uuid": "u2", "message": { "role": "user", "content": text } });
    let mut f = std::fs::OpenOptions::new().append(true).open(e.file(sid)).unwrap();
    writeln!(f, "{line}").unwrap();
}

#[test]
fn the_report_says_why_each_orphan_can_or_cannot_go() {
    let e = Env::new();
    let zone = format!("agent:{DEF}:current");
    e.put(SID1, "the store holds all of it");
    e.put(SID2, "the store holds the first of two");
    put_more(&e, SID2, "only the provider has this");
    e.put(SID3, "no zone of the store has this session");
    e.put(SID4, "a fork copied it");
    e.store(&zone, SID1, "the store holds all of it");
    e.store(&zone, SID2, "the store holds the first of two");
    e.store(&zone, SID4, "a fork copied it");
    e.store("agent:def-fork:current", SID4, "a fork copied it");
    let lines = report(&e, 7, later());
    assert_eq!(lines.len(), 4);
    assert_eq!(why(&lines, SID1), orphans::WHY_MATCHED);
    assert_eq!(why(&lines, SID2), orphans::WHY_NEEDS_IMPORT);
    assert_eq!(why(&lines, SID3), orphans::WHY_NOT_IN_STORE);
    assert_eq!(why(&lines, SID4), orphans::WHY_SEVERAL);
    let two = lines.iter().find(|l| l.sid == SID2).unwrap();
    assert_eq!((two.records, two.matched, two.unmatched), (2, 1, 1));
    assert!(two.bytes > 0 && two.files == 1 && two.idle_days >= 39);
}

#[test]
fn the_report_keeps_the_recent_and_the_newest_session_out_of_the_removable() {
    let e = Env::new();
    let zone = format!("agent:{DEF}:current");
    e.put(SID1, "older");
    e.put(SID2, "newest");
    e.store(&zone, SID1, "older");
    e.store(&zone, SID2, "newest");
    let lines = report(&e, 7, now());
    assert_eq!((why(&lines, SID1), why(&lines, SID2)), (orphans::WHY_RECENT, orphans::WHY_RECENT), "written just now");
    let lines = report(&e, 7, now() + 2 * DAY_MS);
    assert_eq!(why(&lines, SID1), orphans::WHY_MATCHED);
    assert_eq!(why(&lines, SID2), orphans::WHY_NEWEST, "the agent may be in its newest session until the idle limit");
}

#[test]
fn the_report_removes_imports_and_writes_nothing_to_the_store_or_the_files() {
    let e = Env::new();
    let zone = format!("agent:{DEF}:current");
    e.put(SID1, "matched");
    e.put(SID2, "has more");
    put_more(&e, SID2, "only the provider has this");
    e.store(&zone, SID1, "matched");
    e.store(&zone, SID2, "has more");
    let before = (std::fs::read(e.file(SID1)).unwrap(), std::fs::read(e.file(SID2)).unwrap());
    let sizes = |e: &Env| e.fs.zone_ids_with_prefix("").unwrap().len();
    let zones = sizes(&e);
    let lines = report(&e, 7, later());
    assert_eq!(lines.len(), 2);
    assert_eq!((std::fs::read(e.file(SID1)).unwrap(), std::fs::read(e.file(SID2)).unwrap()), before, "no file is touched");
    assert_eq!(sizes(&e), zones, "no zone is made");
    assert!(!zone_has_files(&e, &provider_zone(UID).unwrap()), "nothing is imported");
    let running = e.leases.claim(UID, &Arc::from("a-live-process"), "pane-1", None);
    assert!(running.is_ok(), "no lease is left held by the report");
}

#[test]
fn the_report_is_a_table_beside_the_store_and_totals_by_why() {
    let e = Env::new();
    let zone = format!("agent:{DEF}:current");
    e.put(SID1, "matched");
    e.put(SID2, "has more");
    put_more(&e, SID2, "only the provider has this");
    e.put(SID3, "nobody's");
    e.store(&zone, SID1, "matched");
    e.store(&zone, SID2, "has more");
    let out = e.dir.path().join("store");
    std::fs::create_dir_all(&out).unwrap();
    let records = AgentRecords::new(None);
    let totals = report_to(&e.fs, &e.roots, 7, later(), &records, Some(&out)).unwrap();
    assert_eq!(totals.sessions, 3);
    assert_eq!(totals.by_why[orphans::WHY_MATCHED].0, 1);
    assert_eq!(totals.by_why[orphans::WHY_NEEDS_IMPORT].0, 1);
    assert_eq!(totals.by_why[orphans::WHY_NOT_IN_STORE].0, 1);
    assert_eq!(totals.removable_bytes(), totals.by_why[orphans::WHY_MATCHED].1 + totals.by_why[orphans::WHY_NEEDS_IMPORT].1);
    assert!(totals.removable_bytes() < totals.bytes, "the session the store does not hold is not removable");
    let table = std::fs::read_to_string(out.join("provider-session-report.tsv")).unwrap();
    let rows: Vec<&str> = table.lines().collect();
    assert_eq!(rows[0], "session\tproject\tfiles\tbytes\tidle_days\twhy\trecords\tmatched\tunmatched");
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().any(|r| r.starts_with(SID3) && r.contains("not-in-store")));
    assert!(!table.contains("nobody's") && !table.contains("only the provider has this"), "names and counts only, no conversation text");
    assert!(!out.join("provider-session-report.tsv.tmp").exists());
}

#[test]
fn a_session_whose_files_cannot_be_measured_stays_in_the_report_as_a_proof_that_failed() {
    let e = Env::new();
    e.put(SID1, "has a companion that is not a folder");
    e.put(SID2, "fine");
    e.store(&format!("agent:{DEF}:current"), SID1, "has a companion that is not a folder");
    e.store(&format!("agent:{DEF}:current"), SID2, "fine");
    // `<id>` beside `<id>.jsonl` must be a folder; a plain file there makes the session unsafe to read.
    std::fs::write(e.file(SID1).with_extension(""), "not a folder").unwrap();
    let lines = report(&e, 7, later());
    assert_eq!(lines.len(), 2, "no session is dropped");
    assert_eq!(why(&lines, SID1), orphans::WHY_PROOF_FAILED);
    assert!(lines.iter().find(|l| l.sid == SID1).unwrap().bytes > 0, "sized by its session file");
    assert_eq!(why(&lines, SID2), orphans::WHY_MATCHED);
}

#[test]
fn the_report_runs_only_when_asked_for() {
    let mut extra = HashMap::new();
    assert!(!report_enabled(&extra));
    extra.insert(KEY_REPORT.to_string(), json!("yes"));
    assert!(!report_enabled(&extra), "a mistyped value is off");
    extra.insert(KEY_REPORT.to_string(), json!(true));
    assert!(report_enabled(&extra));
    // The sweep's own switch does not turn it on, and it does not turn the sweep on.
    let mut sweep_only = HashMap::new();
    sweep_only.insert(KEY_SWEEP.to_string(), json!(true));
    assert!(!report_enabled(&sweep_only));
    // The report's own switch does not touch the sweep: the sweep follows its own default (on).
    assert!(Policy::from_extra(&extra).enabled);
    let mut sweep_off = HashMap::new();
    sweep_off.insert(KEY_SWEEP.to_string(), json!(false));
    sweep_off.insert(KEY_REPORT.to_string(), json!(true));
    assert!(!Policy::from_extra(&sweep_off).enabled, "the report does not turn the sweep on");
}

#[test]
fn only_a_real_folder_is_a_provider_home_to_look_in() {
    let e = Env::new();
    let dir = e.dir.path().join("real");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(orphans::real_dir(&dir));
    assert!(!orphans::real_dir(&e.dir.path().join("missing")));
    let file = e.dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    assert!(!orphans::real_dir(&file));
}

#[cfg(unix)]
#[test]
fn a_projects_folder_that_is_a_link_to_another_home_is_never_entered() {
    // The target is outside the folders AgentMux owns: a file there must stay whatever the store says.
    let e = Env::new();
    let outside = e.dir.path().join("person").join("projects").join("p");
    std::fs::create_dir_all(&outside).unwrap();
    let file = outside.join(format!("{SID1}.jsonl"));
    std::fs::write(&file, "{}\n").unwrap();
    let home = e.dir.path().join("shared").join("providers").join("linked");
    std::fs::create_dir_all(&home).unwrap();
    std::os::unix::fs::symlink(e.dir.path().join("person").join("projects"), home.join("projects")).unwrap();
    let zone = format!("agent:{DEF}:current");
    e.store(&zone, SID1, "held");
    e.store(&zone, SID2, "newer");
    let r = orphan_sweep(&e, 7, later());
    assert_eq!((r.orphans, r.removed_files), (0, 0));
    assert!(file.exists());
}
