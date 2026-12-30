// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Conformance of the generated Move in test fixtures with the real Move in code: discovery, inventory,
//! domains, ingest, secret withholding/Vault requests and unfinished threads are run over every generated
//! fixture and compared with its ground truth. A mismatch here is a generator or parser bug and blocks the
//! build.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use sha2::{Digest, Sha256};

use agentmux_srv_core::backend::move_in::inventory::{self, RowState, SessionRow};
use agentmux_srv_core::backend::move_in::plan::{self, Consent};
use agentmux_srv_core::backend::move_in::stores::{Home, Os};
use agentmux_srv_core::backend::move_in::{domains, ingest, parsers, threads, vault_store};
use agentmux_srv_core::backend::storage::filestore::FileStore;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The generator needs Node 22.15+ (`node:sqlite` and `zlib.zstdCompressSync`). The Rust test legs run with
/// whatever Node the image ships; skip with a clear message rather than panic when it is missing or older.
fn node_supports_generator() -> Result<bool, String> {
    let probe = "const [a,b]=process.versions.node.split('.').map(Number); process.exit((a>22||(a===22&&b>=15))?0:3)";
    match Command::new("node").arg("-e").arg(probe).status() {
        Ok(status) if status.success() => Ok(true),
        Ok(status) if status.code() == Some(3) => Ok(false),
        Ok(status) => Err(format!("node version probe failed with {status}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("could not run node: {e}")),
    }
}

fn generate_fixture(root: &Path, platform: &str, persona: &str, scan_only: bool) -> Option<(PathBuf, PathBuf, PathBuf, Value)> {
    match node_supports_generator() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("skipping Move in fixture conformance: node with node:sqlite and zlib.zstdCompressSync (22.15+) is not on PATH");
            return None;
        }
        Err(e) => panic!("Move in fixture conformance cannot check node: {e}"),
    }
    let fixture = root.join("fixture");
    let profile_home = root.join("profile").join("home");
    let profile_appdata = root.join("profile").join("appdata");
    let script = repo_root().join("scripts").join("move-in-testkit").join("generate.mjs");
    assert!(script.is_file(), "generator script missing: {}", script.display());
    let mut cmd = Command::new("node");
    cmd.arg(&script)
        .arg("--platform")
        .arg(platform)
        .arg("--persona")
        .arg(persona)
        .arg("--home")
        .arg(&profile_home)
        .arg("--appdata")
        .arg(&profile_appdata)
        .arg("--out")
        .arg(&fixture)
        .arg("--seed")
        .arg("20261216")
        .arg("--self-check");
    if scan_only {
        cmd.arg("--scan-only");
    }
    let output = cmd.output().expect("node is required to run the Move in fixture conformance test");
    assert!(
        output.status.success(),
        "generator failed for {platform}/{persona}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let ground_truth: Value =
        serde_json::from_str(&fs::read_to_string(fixture.join("ground-truth.json")).unwrap()).unwrap();
    Some((fixture, profile_home, profile_appdata, ground_truth))
}

fn sha256(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

fn path_key(p: &str) -> String {
    let norm = p.replace('\\', "/");
    if cfg!(windows) {
        norm.to_lowercase()
    } else {
        norm
    }
}

fn same_path(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b)
}

fn joined_rel(rel: &str) -> PathBuf {
    rel.split('/').fold(PathBuf::new(), |acc, part| acc.join(part))
}

fn stage_fixture(fixture: &Path, ground_truth: &Value) -> BTreeMap<String, (u64, String)> {
    let mut expected = BTreeMap::new();
    for file in ground_truth["files"].as_array().unwrap() {
        let root = file["root"].as_str().unwrap();
        let rel = file["relPath"].as_str().unwrap();
        let target = PathBuf::from(file["targetPath"].as_str().unwrap());
        let source = fixture.join(root).join(joined_rel(rel));
        let data = fs::read(&source).unwrap_or_else(|e| panic!("cannot read generated {}: {e}", source.display()));
        let bytes = file["bytes"].as_u64().unwrap();
        assert_eq!(data.len() as u64, bytes, "generated size for {rel}");
        let digest = sha256(&data);
        if file.get("sparse").and_then(Value::as_bool) != Some(true) {
            assert_eq!(digest, file["sha256"].as_str().unwrap(), "generated hash for {rel}");
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::copy(&source, &target).unwrap();
        assert_eq!(sha256(&fs::read(&target).unwrap()), digest, "staged copy hash for {rel}");
        expected.insert(path_key(&target.to_string_lossy()), (bytes, digest));
    }
    expected
}

fn files_under(dir: &Path, out: &mut BTreeMap<String, (u64, String)>) {
    if !dir.exists() {
        return;
    }
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            let data = fs::read(&path).unwrap();
            out.insert(path_key(&path.to_string_lossy()), (data.len() as u64, sha256(&data)));
        }
    }
}

fn assert_originals_untouched(home: &Path, appdata: &Path, before: &BTreeMap<String, (u64, String)>) {
    let mut after = BTreeMap::new();
    files_under(home, &mut after);
    files_under(appdata, &mut after);
    assert_eq!(&after, before, "fixture files changed or sidecars were created by Move in");
}

fn problem_category(tool: &str, reason: &str, report: Option<&parsers::ParseReport>) -> &'static str {
    let lower = reason.to_ascii_lowercase();
    if report.is_some_and(|r| r.skipped > 0 || r.partial) {
        "partial-line"
    } else if lower.contains("larger than the") {
        "over-cap"
    } else if lower.contains("binary format") {
        "binary"
    } else if lower.contains("no events.jsonl") {
        "missing-events"
    } else if lower.contains("format version") {
        "unknown-format-version"
    } else if lower.contains("no messages") {
        "no-messages"
    } else if lower.contains("not readable as json") {
        "unreadable-chat"
    } else if tool == "cursor" && (lower.contains("database") || lower.contains("sqlite")) {
        "corrupt-database"
    } else {
        "other"
    }
}

fn display_name(key: &str) -> String {
    let trimmed = key.trim_end_matches('/');
    let last = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let words = last.replace(['-', '_'], " ");
    let words = words.trim();
    if words.is_empty() {
        return "Work".to_string();
    }
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Work".to_string(),
    }
}

fn run_fixture_conformance(platform: &str, persona: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let Some((fixture, home, appdata, gt)) = generate_fixture(tmp.path(), platform, persona, false) else {
        return;
    };
    let before = stage_fixture(&fixture, &gt);
    let os = Os::of(platform).unwrap();
    let request = inventory::Request {
        home: Home {
            os,
            home: home.clone(),
            appdata: appdata.clone(),
        },
        extra_folders: gt["extraFolders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| PathBuf::from(v.as_str().unwrap()))
            .collect(),
        exclusions: Vec::new(),
        tools: Vec::new(),
        consent: Consent::default(),
        now_ms: 1_770_000_000_000,
    };
    let inv = inventory::scan(&request);
    let totals = &gt["totals"];
    let expected_session_count = totals["sessions"].as_u64().unwrap() as usize;
    let expected_parsed = totals["parsed"].as_u64().unwrap() as usize;
    if inv.summary.sessions != expected_session_count
        || inv.summary.parsed != expected_parsed
        || inv.summary.duplicates != totals["duplicates"].as_u64().unwrap() as usize
        || inv.summary.failed != totals["failed"].as_u64().unwrap() as usize
    {
        eprintln!("--- inventory mismatch {platform}/{persona}");
        for tool in &inv.tools {
            eprintln!(
                "tool {} sessions={} parsed={} skipped={} errors={:?}",
                tool.tool.id(),
                tool.sessions,
                tool.parsed,
                tool.skipped,
                inv.problems.iter().filter(|p| p.tool == tool.tool.id()).map(|p| (&p.path, &p.reason)).collect::<Vec<_>>()
            );
        }
        for row in &inv.sessions {
            eprintln!(
                "row {} state={:?} session={} path={} reason={:?}",
                row.tool, row.state, row.session_id, row.path, row.reason
            );
        }
        for s in gt["sessions"].as_array().unwrap() {
            eprintln!(
                "gt  {} {} state={} session={} path={} reasonCategory={:?}",
                s["tool"], s["key"], s["state"], s["sessionId"], s["path"], s["reasonCategory"]
            );
        }
    }
    assert_eq!(inv.summary.sessions, totals["sessions"].as_u64().unwrap() as usize, "{platform}/{persona} sessions");
    assert_eq!(inv.summary.parsed, totals["parsed"].as_u64().unwrap() as usize, "{platform}/{persona} parsed");
    assert_eq!(
        inv.summary.duplicates,
        totals["duplicates"].as_u64().unwrap() as usize,
        "{platform}/{persona} duplicates"
    );
    assert_eq!(inv.summary.failed, totals["failed"].as_u64().unwrap() as usize, "{platform}/{persona} failed");

    // Sessions match by (tool, source path, session id).
    let key_of = |tool: &str, path: &str, session_id: &str| format!("{tool}\0{}\0{session_id}", path_key(path));
    let expected_rows: BTreeMap<String, &Value> = gt["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                key_of(
                    s["tool"].as_str().unwrap(),
                    s["path"].as_str().unwrap(),
                    s["sessionId"].as_str().unwrap(),
                ),
                s,
            )
        })
        .collect();
    let actual_rows: BTreeMap<String, &SessionRow> = inv
        .sessions
        .iter()
        .map(|s| (key_of(&s.tool, &s.path, &s.session_id), s))
        .collect();
    assert_eq!(
        actual_rows.keys().collect::<Vec<_>>(),
        expected_rows.keys().collect::<Vec<_>>(),
        "{platform}/{persona} session row keys"
    );
    for (key, exp) in &expected_rows {
        let row = actual_rows[key];
        assert_eq!(row.state.name(), exp["state"].as_str().unwrap(), "state of {key}");
        assert_eq!(
            row.cwd.as_deref(),
            exp["cwd"].as_str(),
            "cwd of {} {}",
            exp["tool"],
            exp["sessionId"]
        );
        assert_eq!(
            row.messages,
            exp["messages"].as_u64().unwrap() as usize,
            "message count of {} {}",
            exp["tool"],
            exp["sessionId"]
        );
        assert_eq!(
            row.content_hash.as_deref(),
            exp["contentHash"].as_str(),
            "content hash of {} {}",
            exp["tool"],
            exp["sessionId"]
        );
        if let Some(reason_category) = exp["reasonCategory"].as_str() {
            let reason = row.reason.as_deref().unwrap_or("");
            if reason_category == "duplicate-content" || reason_category == "duplicate-cursor" {
                let keeper = exp["duplicateOf"].as_str().unwrap();
                assert!(
                    path_key(reason).contains(&path_key(keeper)),
                    "duplicate reason for {key} should name keeper {keeper}: {reason}"
                );
            }
            if row.state == RowState::Failed {
                let report = inv
                    .problems
                    .iter()
                    .find(|p| p.tool == row.tool && same_path(&p.path, &row.path))
                    .and_then(|p| p.report.as_ref());
                let category = problem_category(&row.tool, reason, report);
                assert_eq!(category, reason_category, "problem category for {key}: {reason}");
            }
        }
        let bytes = exp["bytes"].as_u64().unwrap_or(0);
        if bytes > 0 {
            assert_eq!(row.bytes, bytes, "bytes of {} {}", exp["tool"], exp["sessionId"]);
        }
    }
    // A partial parse carries the counts in the problem report.
    for exp in gt["sessions"].as_array().unwrap() {
        if let Some(partial) = exp["partial"].as_object() {
            let problem = inv
                .problems
                .iter()
                .find(|p| p.tool == exp["tool"].as_str().unwrap() && same_path(&p.path, exp["path"].as_str().unwrap()))
                .unwrap_or_else(|| panic!("no problem for partial {}", exp["key"]));
            let report = problem.report.as_ref().expect("partial problem has a report");
            assert_eq!(report.skipped as u64, partial["skipped"].as_u64().unwrap());
            assert_eq!(report.parsed as u64, partial["parsed"].as_u64().unwrap());
            assert!(report.partial);
        }
    }
    // Problems match ground truth by tool, path and category.
    let expected_problems = gt["problems"].as_array().unwrap();
    assert_eq!(inv.problems.len(), expected_problems.len(), "{platform}/{persona} problem count");
    for exp in expected_problems {
        let tool = exp["tool"].as_str().unwrap();
        let path = exp["path"].as_str().unwrap();
        let category = exp["category"].as_str().unwrap();
        let problem = inv
            .problems
            .iter()
            .find(|p| p.tool == tool && same_path(&p.path, path))
            .unwrap_or_else(|| panic!("missing problem for {tool} {path}: {:?}", inv.problems));
        let actual_category = problem_category(tool, &problem.reason, problem.report.as_ref());
        assert_eq!(actual_category, category, "problem {tool} {path}: {}", problem.reason);
        if let Some(skipped) = exp["skipped"].as_u64() {
            assert_eq!(problem.report.as_ref().unwrap().skipped as u64, skipped);
        }
    }
    // Per-tool lines.
    for tool in inv.tools.iter() {
        let rows: Vec<&Value> = gt["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["tool"].as_str() == Some(tool.tool.id()))
            .collect();
        let parsed = rows.iter().filter(|s| s["state"].as_str() == Some("parsed")).count();
        let skipped = rows.iter().filter(|s| s["state"].as_str() == Some("skipped")).count();
        assert_eq!(tool.sessions, rows.len(), "tool line sessions for {}", tool.tool.id());
        assert_eq!(tool.parsed, parsed, "tool line parsed for {}", tool.tool.id());
        assert_eq!(tool.skipped, skipped, "tool line skipped for {}", tool.tool.id());
    }

    // Domains: default grouping against ground truth, normalized for the host's path rules.
    let built = domains::build(&inv, 1_770_000_000_000);
    let expected_domains = gt["domains"].as_array().unwrap();
    assert_eq!(built.domains.len(), expected_domains.len(), "{platform}/{persona} domain count");
    for exp in expected_domains {
        let exp_key = exp["key"].as_str().unwrap();
        let norm_key = domains::normalise(exp_key);
        let actual = built
            .domains
            .iter()
            .find(|d| d.key == norm_key)
            .unwrap_or_else(|| panic!("missing domain {norm_key} in {:?}", built.domains.iter().map(|d| &d.key).collect::<Vec<_>>()));
        let expected_id = if exp_key == "general" {
            "general".to_string()
        } else {
            format!("d-{}", &sha256(norm_key.as_bytes())[..8])
        };
        assert_eq!(actual.id, expected_id, "domain id for {norm_key}");
        assert_eq!(actual.name.to_lowercase(), exp["name"].as_str().unwrap().to_lowercase(), "domain name for {norm_key}");
        if cfg!(windows) {
            assert_eq!(actual.name, display_name(&norm_key), "domain display name for {norm_key}");
        }
        let expected_sessions: BTreeSet<(String, String, String)> = exp["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["tool"].as_str().unwrap().to_string(),
                    s["sessionId"].as_str().unwrap().to_string(),
                    path_key(s["path"].as_str().unwrap()),
                )
            })
            .collect();
        let actual_sessions: BTreeSet<(String, String, String)> = actual
            .sessions
            .iter()
            .map(|s| (s.tool.clone(), s.session_id.clone(), path_key(&s.path)))
            .collect();
        assert_eq!(actual_sessions, expected_sessions, "sessions in domain {norm_key}");
        let expected_folders: Vec<String> = exp["folders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| domains::normalise(f.as_str().unwrap()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(actual.folders, expected_folders, "folders in domain {norm_key}");
    }

    // Ingest and compare the import report, withheld locations and Vault requests.
    let fs_store = FileStore::open_in_memory().unwrap();
    let data_dir = tmp.path().join("data");
    let report = ingest::run(&fs_store, &inv, &data_dir).unwrap();
    assert_eq!(
        report.imported,
        gt["expected"]["importedSessions"].as_u64().unwrap() as usize,
        "{platform}/{persona} imported sessions"
    );
    assert_eq!((report.skipped, report.appended), (0, 0));
    assert!(report.failed.is_empty(), "ingest failures: {:?}", report.failed);

    let expected_withheld: BTreeSet<(String, String, String, usize)> = gt["plantedValues"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|v| v["withheldLocations"].as_array().unwrap().iter())
        .map(|l| {
            (
                l["tool"].as_str().unwrap().to_string(),
                l["sessionId"].as_str().unwrap().to_string(),
                path_key(l["path"].as_str().unwrap()),
                l["line"].as_u64().unwrap() as usize,
            )
        })
        .collect();
    let actual_withheld: BTreeSet<(String, String, String, usize)> = report
        .withheld
        .iter()
        .map(|w| (w.tool.clone(), w.session_id.clone(), path_key(&w.path), w.line))
        .collect();
    assert_eq!(actual_withheld, expected_withheld, "{platform}/{persona} withheld locations");

    let planted_values: BTreeSet<String> = gt["plantedValues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["value"].as_str().unwrap().to_string())
        .collect();
    let expected_kinds: BTreeMap<String, String> = gt["plantedValues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["value"].as_str().unwrap().to_string(), v["kind"].as_str().unwrap().to_string()))
        .collect();
    let secrets = vault_store::read_secrets(&data_dir, &inv.plan_id).unwrap();
    let stored_values: BTreeSet<String> = secrets.secrets.iter().map(|s| s.value.clone()).collect();
    assert_eq!(stored_values, planted_values, "{platform}/{persona} withheld secrets");
    for secret in &secrets.secrets {
        assert_eq!(expected_kinds.get(&secret.value), Some(&secret.kind), "kind of withheld secret");
    }
    let requests = vault_store::read_requests(&data_dir, &inv.plan_id).unwrap();
    assert_eq!(
        requests.requests.len(),
        gt["expected"]["requestsCount"].as_u64().unwrap() as usize,
        "{platform}/{persona} Vault request count"
    );
    assert!(requests.requests.iter().all(|r| r.status == vault_store::PENDING));

    // Stored session files: no planted value, and the unfinished threads match ground truth.
    let mut stored_threads: Vec<Value> = Vec::new();
    for zone in fs_store.zone_ids_with_prefix(ingest::ZONE_PREFIX).unwrap() {
        let tool = zone.strip_prefix(ingest::ZONE_PREFIX).unwrap().to_string();
        for file in fs_store.list_files(&zone).unwrap() {
            if !file.name.ends_with("transcript.jsonl") {
                continue;
            }
            let bytes = fs_store.read_file(&zone, &file.name).unwrap().unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for value in &planted_values {
                assert!(!text.contains(value), "a planted value leaked into stored {tool} file {}", file.name);
            }
            let first = text.lines().next().unwrap_or("");
            let record: Value = serde_json::from_str(first).unwrap_or(Value::Null);
            let session_id = record["session_id"].as_str().unwrap_or("").to_string();
            if let Some(thread) = threads::extract(&tool, &session_id, text.as_ref()) {
                stored_threads.push(serde_json::json!({
                    "tool": thread.source.tool,
                    "sessionId": thread.source.session_id,
                    "line": thread.source.line,
                    "quote": thread.source.quote,
                    "kind": thread.kind,
                    "title": thread.title,
                    "suggestedTurn": thread.suggested_turn,
                }));
            }
        }
    }
    let expected_threads: Vec<Value> = gt["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            serde_json::json!({
                "tool": t["thread"]["source"]["tool"],
                "sessionId": t["thread"]["source"]["sessionId"],
                "line": t["thread"]["source"]["line"],
                "quote": t["thread"]["source"]["quote"],
                "kind": t["thread"]["kind"],
                "title": t["thread"]["title"],
                "suggestedTurn": t["thread"]["suggestedTurn"],
            })
        })
        .collect();
    let thread_key = |v: &Value| {
        format!(
            "{}\0{}\0{}\0{}\0{}\0{}\0{}",
            v["tool"].as_str().unwrap_or(""),
            v["sessionId"].as_str().unwrap_or(""),
            v["line"].as_u64().unwrap_or(0),
            v["kind"].as_str().unwrap_or(""),
            v["quote"].as_str().unwrap_or(""),
            v["title"].as_str().unwrap_or(""),
            v["suggestedTurn"].as_str().unwrap_or("")
        )
    };
    let stored_keys: BTreeSet<String> = stored_threads.iter().map(thread_key).collect();
    let expected_keys: BTreeSet<String> = expected_threads.iter().map(thread_key).collect();
    assert_eq!(stored_keys, expected_keys, "{platform}/{persona} unfinished threads");

    // No shareable plan file carries a planted value (host-only secrets.json is the one place with values).
    let plan_dir = plan::plan_dir(&data_dir, &inv.plan_id);
    for entry in fs::read_dir(&plan_dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == vault_store::SECRETS_JSON {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        for value in &planted_values {
            assert!(!text.contains(value), "a planted value leaked into plan file {name}");
        }
    }

    assert_originals_untouched(&home, &appdata, &before);
}

#[test]
fn every_generated_fixture_matches_the_real_move_in_code() {
    for platform in ["linux", "macos", "windows"] {
        for persona in ["riley", "alex"] {
            run_fixture_conformance(platform, persona);
        }
    }
}

#[test]
fn the_scan_only_fixture_reports_a_corrupt_database_without_crashing() {
    let tmp = tempfile::tempdir().unwrap();
    let Some((fixture, home, appdata, gt)) = generate_fixture(tmp.path(), "linux", "riley", true) else {
        return;
    };
    let _before = stage_fixture(&fixture, &gt);
    let inv = inventory::scan(&inventory::Request {
        home: Home {
            os: Os::Linux,
            home,
            appdata,
        },
        extra_folders: Vec::new(),
        exclusions: Vec::new(),
        tools: Vec::new(),
        consent: Consent::default(),
        now_ms: 1_770_000_000_000,
    });
    assert_eq!(inv.summary.failed, 1);
    assert_eq!(inv.summary.parsed, 0);
    let problem = inv.problems.first().expect("corrupt database is listed as a problem");
    assert_eq!(problem.tool, "cursor");
    assert_eq!(
        problem_category(&problem.tool, &problem.reason, problem.report.as_ref()),
        "corrupt-database"
    );
    assert!(inv.sessions.iter().all(|r| r.state == RowState::Failed));
}
