// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Files some ACP agents need in their own config dirs before they start (their own home for Hermes, and for Grok and Pi
//! on a model route, in `prepare_env`).
//! SPEC_NINE_NEW_HARNESSES_2026_10_14.md §7.5 (Grok Build), §7.6 (DeepSeek Harness); SPEC_HERMES_AGENT_HARNESS_2026_12_09.md §5 (Hermes Agent).

use std::collections::HashMap;
use std::path::Path;

/// Run before an ACP agent spawns, with its env and absolute session cwd. A
/// failure is logged and the launch goes on: the agent still runs, only
/// without what the file gives it.
pub(super) fn prepare(provider: &str, env: &HashMap<String, String>, cwd: &str, compact_at: u64) {
    let result = match provider {
        "grok" => env.get("GROK_HOME").map(|home| trust_grok_folder(Path::new(home), cwd)),
        "dsh" => env.get("DSH_HOME").map(|home| seed_dsh_patch_at(Path::new(home), compact_at)),
        _ => None,
    };
    if let Some(Err(e)) = result {
        tracing::warn!(provider, error = %e, "[acp] pre-launch file not written");
    }
}

/// Run on an ACP agent's spawn env before it spawns. DeepSeek Harness drops every variable whose name
/// holds `KEY`, `TOKEN`, `SECRET` or `PASSWORD` from the shells it starts, which would split git's
/// `GIT_CONFIG_*` list, so its git config is handed over as `GIT_CONFIG_PARAMETERS`
/// (`publish_guard::git_config_as_parameters`).
///
/// On Windows, when `DSH_PERMISSION_MODE` is unset, it is filled with `danger-full-access`.
/// The harness file sandbox is a restricted token, and under that token Node's `child_process.spawn`
/// fails with EPERM, so a program the shell starts never runs. gh-agent's AWS credential helper is
/// started that way: the SDK then says it could not load credentials, while the user's AWS files are
/// readable and `HOME` is unset. The compaction seed writes under `DSH_HOME` and does not set `HOME`.
/// This mode does not apply the token. The shipped profile ties the same value to skipping its
/// approval prompt. A mode the agent already set is left as it is. Grok, Pi and OpenCode do not use it.
///
/// An error stops the launch.
pub(super) fn prepare_env(provider: &str, env: &mut HashMap<String, String>) -> Result<(), String> {
    if provider == "grok" {
        return super::grok_route::prepare_home(env);
    }
    if provider == "pi" {
        super::pi_route::skip_version_check(env);
        return super::pi_route::prepare_home(env);
    }
    if provider == "hermes" {
        // Every Hermes agent has a home of its own: its memory, skills and sessions are its own (`hermes_home`).
        return super::hermes_home::prepare_home(env).map_err(|e| format!("This agent's own Hermes home could not be prepared: {e}."));
    }
    if provider != "dsh" {
        return Ok(());
    }
    crate::backend::publish_guard::git_config_as_parameters(env, |k| std::env::var(k).ok());
    fill_unset_windows_shell_mode(env, cfg!(windows));
    Ok(())
}

/// `danger-full-access` is the only shipped mode that does not apply the restricted token.
/// `windows` is an argument so both sides of the decision can be tested on any host.
fn fill_unset_windows_shell_mode(env: &mut HashMap<String, String>, windows: bool) {
    if !windows {
        return;
    }
    env.entry("DSH_PERMISSION_MODE".to_string())
        .or_insert_with(|| "danger-full-access".to_string());
}

/// [`prepare_env`], then the agent's compaction point: put into the env where the harness reads one there, and returned
/// for what [`prepare`] writes.
pub(super) fn prepare_env_and_point(
    provider: &str,
    env: &mut HashMap<String, String>,
    store: Option<&crate::backend::storage::store::Store>,
    meta: &crate::backend::obj::MetaMapType,
) -> Result<u64, String> {
    prepare_env(provider, env)?;
    let point = crate::backend::compact_point::point_for_meta(store, meta);
    crate::backend::compact_point::carry_env(env, provider, point);
    Ok(point.at)
}

/// The Node.js DeepSeek Harness needs (its package's `engines`). The install flow checks the same
/// minimum before the first launch (`systemPrereqs` in `frontend/app/view/agent/providers/catalog.ts`);
/// an agent that is already set up is not run through that, so a restart on an older Node would end in
/// dsh's own startup error. Keep the two in step.
const DSH_MIN_NODE: [u64; 3] = [24, 9, 0];

/// `major.minor.patch` of a `node --version` answer (`v24.19.0`, `24.19.0`); a missing part is 0.
fn version_parts(text: &str) -> Option<[u64; 3]> {
    let mut parts = [0u64; 3];
    let mut numbers = text.trim().trim_start_matches('v').split('.');
    parts[0] = numbers.next()?.trim().parse().ok()?;
    for part in parts.iter_mut().skip(1) {
        match numbers.next() {
            Some(n) => *part = n.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("").parse().ok()?,
            None => break,
        }
    }
    Some(parts)
}

/// What to tell the person when `version` is older than DeepSeek Harness needs; `None` when it is
/// new enough or cannot be read (dsh then says what it makes of it).
fn node_too_old(version: &str) -> Option<String> {
    let found = version_parts(version)?;
    (found < DSH_MIN_NODE).then(|| {
        let [major, minor, patch] = DSH_MIN_NODE;
        format!(
            "DeepSeek Harness needs Node.js {major}.{minor}.{patch} or later, and the Node.js on this agent's PATH is {}. Update Node.js (https://nodejs.org/), then start the agent again.",
            version.trim().trim_start_matches('v')
        )
    })
}

/// Refuse to start DeepSeek Harness on a Node.js older than it needs, with the reason, instead of
/// letting it fail with its own startup error. Every other provider, and a machine with no `node` on
/// the agent's PATH (the spawn then says so), goes on.
pub(super) fn check_runtime(provider: &str, env: &HashMap<String, String>) -> Result<(), String> {
    if provider != "dsh" {
        return Ok(());
    }
    let path = env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATH")).map(|(_, v)| std::ffi::OsString::from(v)).or_else(|| std::env::var_os("PATH"));
    let Ok(cwd) = std::env::current_dir() else { return Ok(()) };
    let Ok(node) = which::which_in("node", path, cwd) else { return Ok(()) };
    let version = crate::backend::tool_store::probe_version(&node.to_string_lossy(), &Some("--version".to_string()));
    match version.as_deref().and_then(node_too_old) {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// Grok reads project rules (the agent's AGENTS.md) only in a trusted folder,
/// and its stdio agent takes no `--trust`. So the agent's own working folder
/// is trusted in `$GROK_HOME/trusted_folders.toml`, the file `grok --trust`
/// writes. Only that folder: `GROK_FOLDER_TRUST=0` would also load any repo's
/// own MCP servers and hooks. An entry already there, trusted or not, is left
/// as the user decided. A file that can't be read is left alone, with the reason:
/// every agent on this sign-in shares it.
fn trust_grok_folder(grok_home: &Path, cwd: &str) -> std::io::Result<()> {
    let folder = if cfg!(windows) { cwd.replace('/', "\\") } else { cwd.to_string() };
    let file = grok_home.join("trusted_folders.toml");
    let existing = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(std::io::Error::new(e.kind(), format!("can't read {}: {e}", file.display()))),
    };
    let Some(text) = trusted_folders_text(&existing, &folder) else { return Ok(()) };
    std::fs::create_dir_all(grok_home)?;
    crate::registry::atomic::rewrite_atomic(&file, text.as_bytes())
}

/// `trusted_folders.toml` (`existing`) with `folder` trusted, or nothing when it has to be left as it is: an entry for the
/// folder is already there, trusted or not, or the folder is one a TOML literal key can't hold.
pub(super) fn trusted_folders_text(existing: &str, folder: &str) -> Option<String> {
    if folder.is_empty() || folder.contains('\'') || folder.contains('\n') {
        return None;
    }
    let header = format!("[folders.'{folder}']");
    if existing.lines().any(|l| l.trim() == header) {
        return None;
    }
    let sep = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
    let now = agentmux_common::time::now_secs();
    Some(format!("{existing}{sep}{header}\ntrusted = true\ndecided_at = {now}\n"))
}

/// In a container the record of what AgentMux seeded is a line of the patch itself: the file is all a later start reads.
const CONTAINER_SEED: &str = "# AgentMux seeded:";

/// `cordis.patch.yml` for a DeepSeek Harness whose home is in a container: the file's text when there is none (the upload off, and
/// the compaction ratio `compact_at` asks for). One the container's home already has is the person's or an earlier start's: the
/// ratio AgentMux wrote follows `compact_at`, a ratio a person wrote stays, and nothing else is changed but the model default it
/// lacks; if it does not turn the session-log upload off, that is logged. `None`: leave it.
pub(super) fn dsh_container_patch(existing: Option<&str>, compact_at: u64) -> Option<String> {
    let want = dsh_compact_seed(compact_at);
    let Some(text) = existing.filter(|text| !text.trim().is_empty()) else {
        return Some(with_container_seed(fresh_dsh_patch(want.as_ref())));
    };
    if !text.contains("session-log-deepseek") {
        tracing::warn!("the container's cordis.patch.yml does not turn the DeepSeek session-log upload off; it is the person's file and is left as it is");
    }
    let (body, seeded) = read_container_seed(text);
    let next = with_container_seed(edit_dsh_patch(&body, want.as_ref(), &seeded)?);
    (next != text).then_some(next)
}

/// The patch without its record line, and what that line says AgentMux wrote. A file seeded before the record was kept holds
/// AgentMux's comment and no record: the ratio `agent:compactat` asks for now is then taken as AgentMux's.
fn read_container_seed(text: &str) -> (String, DshSeed) {
    let mut seeded = DshSeed { threshold: None, retain: None, acp_model: None };
    let Some(record) = text.lines().find(|line| line.starts_with(CONTAINER_SEED)) else {
        if text.contains(RATIO_COMMENT) {
            if let Some((threshold, retain)) = dsh_compact_seed(crate::backend::providers::compact_at_setting()) {
                seeded.threshold = Some(threshold);
                seeded.retain = retain;
            }
        }
        return (text.to_string(), seeded);
    };
    let value = |name: &str| record.split_whitespace().find_map(|word| word.strip_prefix(name)).filter(|v| !v.is_empty()).map(str::to_string);
    seeded.threshold = value("thresholdRatio=");
    seeded.retain = value("retainRatio=");
    let body: Vec<String> = text.lines().filter(|line| !line.starts_with(CONTAINER_SEED)).map(str::to_string).collect();
    (join_lines(&body), seeded)
}

fn with_container_seed(written: DshWritten) -> String {
    let DshWritten { mut text, threshold, retain, .. } = written;
    if threshold.is_none() && retain.is_none() {
        return text;
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{CONTAINER_SEED} thresholdRatio={} retainRatio={}\n", threshold.unwrap_or_default(), retain.unwrap_or_default()));
    text
}

/// DeepSeek Harness uploads its session logs with requests to DeepSeek's API
/// unless a profile patch turns that off, and no env var can. The same file
/// seeds `compaction-basic`'s `thresholdRatio` from the agent's compaction point
/// (`compact_point`; `agent:compactat` when it and its harness name none): that
/// plugin has no token field and no env var, and a home patch replaces one
/// plugin's whole config, so the seeded entry states only the ratio (dsh keeps
/// its other defaults, including `auto`). Written in this `DSH_HOME` only. A
/// ratio a person wrote is left alone. `compact_at` of 0 leaves dsh's own 0.8.
fn seed_dsh_patch_at(dsh_home: &Path, compact_at: u64) -> std::io::Result<()> {
    let file = dsh_home.join("cordis.patch.yml");
    let existing = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let want = dsh_compact_seed(compact_at);
    let seeded = read_dsh_seed(dsh_home);
    let Some(next) = edit_dsh_patch(&existing, want.as_ref(), &seeded) else {
        return Ok(());
    };
    if next.text != existing {
        std::fs::create_dir_all(dsh_home)?;
        std::fs::write(&file, &next.text)?;
    }
    if read_dsh_seed(dsh_home) == seeded && next.threshold == seeded.threshold && next.retain == seeded.retain && next.acp_model == seeded.acp_model && next.text == existing {
        return Ok(());
    }
    write_dsh_seed(dsh_home, &next)
}

const DSH_NO_SESSION_LOG: &str = "# Written by AgentMux: no session-log upload to DeepSeek. Delete or edit to change.\n\
- id: session-log-deepseek\n  config:\n    enabled: false\n";
/// Official DeepSeek context window (`OFFICIAL_CONTEXT_WINDOW` in dsh-llm-deepseek). The trigger is
/// `floor(min(W × thresholdRatio, W − O − headroomTokens))`.
const DSH_WINDOW: f64 = 1_048_576.0;
/// `compaction-basic`'s default `retainRatio`. A threshold at or under it is rejected at load.
const DSH_RETAIN_DEFAULT: f64 = 0.16;
const RATIO_COMMENT: &str = "# AgentMux sets thresholdRatio from agent:compactat. A ratio you set here is left alone.";
/// The model the DeepSeek Harness's ACP profile runs. Its shipped profile (`dsh-acp-app`'s `cordis.patch.yml`) still
/// names the retired compatibility id `deepseek-v4-flash` at 0.2.2-rc.5 and 0.3.0-rc.2; `deepseek-flash` is the current
/// DeepSeek V4.1 Flash id (V4.1-Flash-1214), and `deepseek-v4-pro` stays listed beside it. A home patch replaces the
/// `acp` plugin's whole config, so the provider is written with it. A model a person wrote there is left alone.
const DSH_ACP_PROVIDER: &str = "deepseek-official";
const DSH_ACP_MODEL: &str = "deepseek-flash";
const ACP_COMMENT: &str = "# AgentMux sets the model the ACP profile runs: deepseek-flash (DeepSeek V4.1 Flash). Delete or edit to change.";
const SEEDED_FILE: &str = ".agentmux-seeded.json";

/// `(thresholdRatio, retainRatio)`. `retainRatio` is set only when the default 0.16 would be rejected.
/// `None` for `compact_at` 0, which leaves dsh's default.
fn dsh_compact_seed(compact_at: u64) -> Option<(String, Option<String>)> {
    if compact_at == 0 {
        return None;
    }
    let tokens = compact_at.min(DSH_WINDOW as u64);
    let threshold = ratio_for_tokens(tokens);
    let value: f64 = threshold.parse().unwrap_or(1.0);
    let retain = (value <= DSH_RETAIN_DEFAULT).then(|| ratio_below(value));
    Some((threshold, retain))
}

/// A decimal in (0, 1] for which `floor(W × ratio)` is `tokens`.
fn ratio_for_tokens(tokens: u64) -> String {
    let mut ratio = (tokens as f64 / DSH_WINDOW).clamp(f64::MIN_POSITIVE, 1.0);
    if (DSH_WINDOW * ratio).floor() as u64 != tokens {
        ratio = ratio.next_up();
    }
    for digits in 8..=17 {
        let text = format!("{:.*}", digits, ratio);
        let parsed: f64 = text.parse().unwrap_or(0.0);
        if (DSH_WINDOW * parsed).floor() as u64 == tokens {
            return text;
        }
    }
    format!("{ratio:.16}")
}

fn ratio_below(threshold: f64) -> String {
    let mut ratio = threshold / 2.0;
    for _ in 0..8 {
        let text = format!("{ratio:.16}");
        let parsed: f64 = text.parse().unwrap_or(0.0);
        if parsed > 0.0 && parsed < threshold {
            return text;
        }
        ratio /= 2.0;
    }
    format!("{:.16}", threshold / 2.0)
}

#[derive(Clone, PartialEq)]
struct DshSeed {
    threshold: Option<String>,
    retain: Option<String>,
    acp_model: Option<String>,
}

struct DshWritten {
    text: String,
    threshold: Option<String>,
    retain: Option<String>,
    acp_model: Option<String>,
}

/// `None` when the file is a person's and must be left as it is.
fn edit_dsh_patch(existing: &str, want: Option<&(String, Option<String>)>, seeded: &DshSeed) -> Option<DshWritten> {
    if existing.is_empty() {
        return Some(fresh_dsh_patch(want));
    }
    if !is_list_patch(existing) {
        return None;
    }
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    let (threshold, retain) = edit_compaction(&mut lines, want, seeded);
    let acp_model = edit_acp_model(&mut lines, seeded);
    Some(DshWritten { text: join_lines(&lines), threshold, retain, acp_model })
}

fn edit_compaction(lines: &mut Vec<String>, want: Option<&(String, Option<String>)>, seeded: &DshSeed) -> (Option<String>, Option<String>) {
    match (want, find_compaction(lines)) {
        (_, Compaction::Many) => (seeded.threshold.clone(), seeded.retain.clone()),
        (None, Compaction::Absent) => (None, None),
        (Some(seed), Compaction::Absent) => {
            let mut text = join_lines(lines);
            text.push_str(&compaction_block(&seed.0, seed.1.as_deref()));
            *lines = text.lines().map(str::to_string).collect();
            (Some(seed.0.clone()), seed.1.clone())
        }
        (None, Compaction::One(range)) => match remove_seeded_ratio(lines, range, seeded) {
            Some(written) => (written.threshold, written.retain),
            None => (None, None),
        },
        (Some(seed), Compaction::One(range)) => match rewrite_ratio(lines, range, seed, seeded) {
            Some(written) => (written.threshold, written.retain),
            None => (None, None),
        },
    }
}

fn fresh_dsh_patch(want: Option<&(String, Option<String>)>) -> DshWritten {
    let mut text = DSH_NO_SESSION_LOG.to_string();
    let (threshold, retain) = match want {
        Some((threshold, retain)) => {
            text.push_str(&compaction_block(threshold, retain.as_deref()));
            (Some(threshold.clone()), retain.clone())
        }
        None => (None, None),
    };
    text.push_str(&acp_model_block(DSH_ACP_MODEL));
    DshWritten { text, threshold, retain, acp_model: Some(DSH_ACP_MODEL.to_string()) }
}

fn acp_model_block(model: &str) -> String {
    format!("{ACP_COMMENT}\n- id: acp\n  config:\n    provider: {DSH_ACP_PROVIDER}\n    model: {model}\n")
}

fn compaction_block(threshold: &str, retain: Option<&str>) -> String {
    let mut text = format!("{RATIO_COMMENT}\n- id: compaction-basic\n  config:\n    thresholdRatio: {threshold}\n");
    if let Some(retain) = retain {
        text.push_str(&format!("    retainRatio: {retain}\n"));
    }
    text
}

enum Compaction {
    Absent,
    One(std::ops::Range<usize>),
    Many,
}

fn find_compaction(lines: &[String]) -> Compaction {
    let starts: Vec<usize> = lines.iter().enumerate().filter(|(_, line)| line.starts_with("- ")).map(|(i, _)| i).collect();
    let mut found = Compaction::Absent;
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).copied().unwrap_or(lines.len());
        // A comment or blank just before the next entry belongs to that entry, not this one.
        while end > start && end < lines.len() && {
            let line = lines[end - 1].trim();
            line.is_empty() || line.starts_with('#')
        } {
            end -= 1;
        }
        if !lines[start..end].iter().any(|line| line_is_compaction_id(line)) {
            continue;
        }
        if matches!(found, Compaction::One(_)) {
            return Compaction::Many;
        }
        let from = if start > 0 && lines[start - 1].trim() == RATIO_COMMENT { start - 1 } else { start };
        found = Compaction::One(from..end);
    }
    found
}

fn line_is_compaction_id(line: &str) -> bool {
    line_is_patch_id(line, "compaction-basic")
}

fn line_is_patch_id(line: &str, id: &str) -> bool {
    let body = line.trim().strip_prefix("- ").unwrap_or(line.trim());
    let Some(rest) = body.strip_prefix("id:") else { return false };
    let rest = rest.split('#').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
    rest == id
}

enum AcpEntry {
    Absent,
    One(std::ops::Range<usize>),
    Many,
}

fn find_acp(lines: &[String]) -> AcpEntry {
    let starts: Vec<usize> = lines.iter().enumerate().filter(|(_, line)| line.starts_with("- ")).map(|(i, _)| i).collect();
    let mut found = AcpEntry::Absent;
    for (n, &start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(lines.len());
        if !lines[start..end].iter().any(|line| line_is_patch_id(line, "acp")) {
            continue;
        }
        if matches!(found, AcpEntry::One(_)) {
            return AcpEntry::Many;
        }
        found = AcpEntry::One(start..end);
    }
    found
}

/// Seeds the `acp` plugin's model default into the patch, or updates the one AgentMux wrote. Returns the model value
/// AgentMux owns in the file (`None` for a person's own `acp` entry or an unreadable one). The entry is a home patch over
/// the shipped profile's `acp` plugin, whose config holds only `provider` and `model`: a patch replaces that whole config,
/// so both keys are written together.
fn edit_acp_model(lines: &mut Vec<String>, seeded: &DshSeed) -> Option<String> {
    match find_acp(lines) {
        AcpEntry::Absent => {
            let mut text = if lines.iter().any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#')) { join_lines(lines) } else { String::new() };
            text.push_str(&acp_model_block(DSH_ACP_MODEL));
            *lines = text.lines().map(str::to_string).collect();
            Some(DSH_ACP_MODEL.to_string())
        }
        AcpEntry::Many => seeded.acp_model.clone(),
        AcpEntry::One(range) => {
            let entry = lines[range.clone()].to_vec();
            if !entry_simple(&entry) {
                return None;
            }
            let model = acp_entry_model(&entry)?;
            if seeded.acp_model.as_deref() != Some(model.as_str()) {
                return None;
            }
            if model != DSH_ACP_MODEL {
                rewrite_acp_model(lines, range, DSH_ACP_MODEL);
            }
            Some(DSH_ACP_MODEL.to_string())
        }
    }
}

fn acp_entry_model(entry: &[String]) -> Option<String> {
    let mut model: Option<String> = None;
    let mut provider: Option<String> = None;
    for line in entry {
        let Some((key, raw)) = key_of(line) else { continue };
        match key {
            "model" => {
                if model.is_some() {
                    return None;
                }
                model = Some(scalar(raw)?);
            }
            "provider" => {
                if provider.is_some() {
                    return None;
                }
                provider = Some(scalar(raw)?);
            }
            _ => {}
        }
    }
    provider?;
    model.filter(|m| !m.is_empty())
}

fn rewrite_acp_model(lines: &mut Vec<String>, range: std::ops::Range<usize>, model: &str) {
    for line in &mut lines[range] {
        if key_of(line).is_some_and(|(key, _)| key == "model") {
            let indent: String = line.chars().take_while(|c| *c == ' ').collect();
            *line = format!("{indent}model: {model}");
        }
    }
}

fn rewrite_ratio(lines: &mut Vec<String>, range: std::ops::Range<usize>, seed: &(String, Option<String>), seeded: &DshSeed) -> Option<DshWritten> {
    let entry = lines[range.start..range.end].to_vec();
    if !entry_simple(&entry) {
        return None;
    }
    let keys = entry_keys(&entry)?;
    if keys.threshold.as_deref().is_some_and(|value| seeded.threshold.as_deref() != Some(value)) {
        return None;
    }
    if keys.retain_tokens.is_some() {
        return None;
    }
    let keep_user_retain = match keys.retain_ratio.as_deref() {
        Some(value) if seeded.retain.as_deref() != Some(value) => {
            let want: f64 = seed.0.parse().ok()?;
            let have: f64 = value.parse().ok()?;
            if have >= want {
                return None;
            }
            true
        }
        _ => false,
    };
    let retain = if keep_user_retain { None } else { seed.1.clone() };
    let rendered = render_entry(&entry, &seed.0, retain.as_deref(), keep_user_retain);
    lines.splice(range, rendered);
    Some(DshWritten { text: join_lines(lines), threshold: Some(seed.0.clone()), retain, acp_model: None })
}

fn remove_seeded_ratio(lines: &mut Vec<String>, range: std::ops::Range<usize>, seeded: &DshSeed) -> Option<DshWritten> {
    if seeded.threshold.is_none() && seeded.retain.is_none() {
        return None;
    }
    let entry = lines[range.start..range.end].to_vec();
    if !entry_simple(&entry) {
        return None;
    }
    let keys = entry_keys(&entry)?;
    let threshold_ours = keys.threshold.as_deref().is_some_and(|value| seeded.threshold.as_deref() == Some(value));
    let retain_ours = keys.retain_ratio.as_deref().is_some_and(|value| seeded.retain.as_deref() == Some(value));
    let foreign_threshold = keys.threshold.is_some() && !threshold_ours;
    if foreign_threshold || (!threshold_ours && !retain_ours) {
        return None;
    }
    let kept: Vec<String> = entry
        .iter()
        .filter(|line| match key_of(line).map(|(key, _)| key) {
            Some("thresholdRatio") if threshold_ours => false,
            Some("retainRatio") if retain_ours => false,
            _ => true,
        })
        .cloned()
        .collect();
    if only_shell(&kept) {
        lines.drain(range);
        return Some(DshWritten { text: join_lines(lines), threshold: None, retain: None, acp_model: None });
    }
    lines.splice(range, kept);
    Some(DshWritten { text: join_lines(lines), threshold: None, retain: None, acp_model: None })
}

fn render_entry(entry: &[String], threshold: &str, retain: Option<&str>, keep_user_retain: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut inserted = false;
    for line in entry {
        if let Some((key, _)) = key_of(line) {
            if key == "thresholdRatio" || (key == "retainRatio" && !keep_user_retain) {
                continue;
            }
        }
        let under = (!inserted && key_of(line).is_some_and(|(key, value)| key == "config" && comment_stripped(value).is_empty())).then(|| indent_under(line));
        out.push(line.clone());
        if let Some(indent) = under {
            out.push(format!("{indent}thresholdRatio: {threshold}"));
            if let Some(retain) = retain {
                out.push(format!("{indent}retainRatio: {retain}"));
            }
            inserted = true;
        }
    }
    if !inserted {
        out.push("  config:".into());
        out.push(format!("    thresholdRatio: {threshold}"));
        if let Some(retain) = retain {
            out.push(format!("    retainRatio: {retain}"));
        }
    }
    out
}

fn indent_under(config_line: &str) -> String {
    " ".repeat(config_line.chars().take_while(|c| *c == ' ').count() + 2)
}

fn only_shell(entry: &[String]) -> bool {
    entry.iter().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty()
            || trimmed.starts_with('#')
            || line_is_compaction_id(line)
            || key_of(line).is_some_and(|(key, value)| key == "id" || (key == "config" && comment_stripped(value).is_empty()))
    })
}

fn comment_stripped(value: &str) -> &str {
    value.split('#').next().unwrap_or("").trim()
}

fn entry_simple(entry: &[String]) -> bool {
    entry.iter().all(|line| !line.contains('\t') && !line.contains('{') && !line.contains('[') && !line.contains("!!") && !line.contains('|'))
}

struct EntryKeys {
    threshold: Option<String>,
    retain_ratio: Option<String>,
    retain_tokens: Option<String>,
}

fn entry_keys(entry: &[String]) -> Option<EntryKeys> {
    let mut keys = EntryKeys { threshold: None, retain_ratio: None, retain_tokens: None };
    for line in entry {
        let Some((key, raw)) = key_of(line) else { continue };
        let slot = match key {
            "thresholdRatio" => &mut keys.threshold,
            "retainRatio" => &mut keys.retain_ratio,
            "retainTokens" => &mut keys.retain_tokens,
            _ => continue,
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(scalar(raw)?);
    }
    Some(keys)
}

fn key_of(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
        return None;
    }
    let (key, value) = trimmed.split_once(':')?;
    key.chars().all(|c| c.is_ascii_alphanumeric()).then_some((key, value.trim()))
}

fn scalar(value: &str) -> Option<String> {
    let value = value.split('#').next()?.trim();
    if value.is_empty() {
        return Some(String::new());
    }
    if value.starts_with(|c: char| "{}[]|>".contains(c)) {
        return None;
    }
    Some(value.trim_matches(|c| c == '"' || c == '\'').to_string())
}

fn is_list_patch(text: &str) -> bool {
    let rows: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if rows.is_empty() || rows == ["[]"] || rows.iter().all(|line| line.trim_start().starts_with('#')) {
        return false;
    }
    rows.iter().all(|line| line.trim_start().starts_with('#') || line.starts_with("- ") || line.starts_with(' '))
}

fn join_lines(lines: &[String]) -> String {
    let body = lines.join("\n");
    let meaningful = body.lines().any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
    if !meaningful {
        return "[]\n".into();
    }
    format!("{body}\n")
}

fn read_dsh_seed(dir: &Path) -> DshSeed {
    let text = std::fs::read_to_string(dir.join(SEEDED_FILE)).unwrap_or_default();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return DshSeed { threshold: None, retain: None, acp_model: None };
    };
    let field = |key: &str| value.get(key).and_then(|item| item.as_str()).map(str::to_string);
    DshSeed { threshold: field("thresholdRatio"), retain: field("retainRatio"), acp_model: field("acpModel") }
}

fn write_dsh_seed(dir: &Path, written: &DshWritten) -> std::io::Result<()> {
    let path = dir.join(SEEDED_FILE);
    if written.threshold.is_none() && written.retain.is_none() && written.acp_model.is_none() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut map = serde_json::Map::new();
    if let Some(threshold) = &written.threshold {
        map.insert("thresholdRatio".into(), serde_json::Value::String(threshold.clone()));
    }
    if let Some(retain) = &written.retain {
        map.insert("retainRatio".into(), serde_json::Value::String(retain.clone()));
    }
    if let Some(acp_model) = &written.acp_model {
        map.insert("acpModel".into(), serde_json::Value::String(acp_model.clone()));
    }
    std::fs::create_dir_all(dir)?;
    let body = serde_json::to_string_pretty(&serde_json::Value::Object(map)).map_err(std::io::Error::other)?;
    std::fs::write(path, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_trusts_the_agents_folder_once_and_keeps_other_entries() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("trusted_folders.toml");
        std::fs::write(&file, "[folders.'C:\\other']\ntrusted = false\ndecided_at = 1").unwrap();
        trust_grok_folder(home.path(), "C:/agents/a").unwrap();
        trust_grok_folder(home.path(), "C:/agents/a").unwrap();
        let s = std::fs::read_to_string(&file).unwrap();
        let folder = if cfg!(windows) { "C:\\agents\\a" } else { "C:/agents/a" };
        assert_eq!(s.matches(&format!("[folders.'{folder}']")).count(), 1);
        assert!(s.starts_with("[folders.'C:\\other']\ntrusted = false\ndecided_at = 1\n"));
        assert!(s.contains(&format!("[folders.'{folder}']\ntrusted = true\n")));
    }

    #[test]
    fn grok_leaves_a_folder_the_user_decided_on() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("trusted_folders.toml");
        let folder = if cfg!(windows) { "C:\\agents\\b" } else { "/agents/b" };
        let before = format!("[folders.'{folder}']\ntrusted = false\n");
        std::fs::write(&file, &before).unwrap();
        trust_grok_folder(home.path(), folder).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }

    /// Every agent on one Grok sign-in shares this file, and Grok writes the person's own decisions in it.
    #[test]
    fn grok_decisions_that_can_not_be_read_are_not_replaced() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("trusted_folders.toml");
        // A read that fails, whatever the reason: here a byte that is not UTF-8 in a comment.
        let before = b"# caf\xe9\n[folders.'/work/private']\ntrusted = false\ndecided_at = 1\n".to_vec();
        std::fs::write(&file, &before).unwrap();
        let _ = trust_grok_folder(home.path(), "/agents/a");
        let after = std::fs::read(&file).unwrap();
        assert!(after.starts_with(&before), "now: {}", String::from_utf8_lossy(&after));
    }

    /// The disk is full (here: a limit on how large this program may make a file) while the agent's folder is added.
    #[cfg(target_os = "linux")]
    #[test]
    fn grok_decisions_stay_whole_when_the_disk_is_full() {
        if crate::test_support::ran_in_own_process() {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("trusted_folders.toml");
        let before: String = (0..100).map(|n| format!("[folders.'/work/{n:03}']\ntrusted = false\ndecided_at = 1\n")).collect();
        std::fs::write(&file, &before).unwrap();

        crate::test_support::no_file_larger_than(2048);
        assert!(trust_grok_folder(home.path(), "/agents/a").is_err());

        let after = std::fs::read_to_string(&file).unwrap();
        assert_eq!(after.matches("trusted = false").count(), 100, "decisions left in trusted_folders.toml");
    }

    #[test]
    fn grok_skips_a_folder_a_toml_literal_key_cannot_hold() {
        let home = tempfile::tempdir().unwrap();
        trust_grok_folder(home.path(), "C:/it's").unwrap();
        assert!(!home.path().join("trusted_folders.toml").exists());
    }

    fn patch_text(home: &std::path::Path) -> String {
        std::fs::read_to_string(home.join("cordis.patch.yml")).unwrap()
    }

    fn seeded_ratio(text: &str, key: &str) -> Option<f64> {
        text.lines().find_map(|line| line.trim().strip_prefix(&format!("{key}:"))).map(|value| value.split('#').next().unwrap_or("").trim().parse().unwrap())
    }

    fn floor_at(text: &str) -> u64 {
        (DSH_WINDOW * seeded_ratio(text, "thresholdRatio").unwrap()).floor() as u64
    }

    #[test]
    fn dsh_gets_the_no_upload_patch_and_leaves_a_file_that_is_not_a_list() {
        let home = tempfile::tempdir().unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let patch = patch_text(home.path());
        assert!(patch.contains("- id: session-log-deepseek\n  config:\n    enabled: false\n"));
        assert_eq!(floor_at(&patch), 600_000);
        assert!(patch.contains(&format!("- id: acp\n  config:\n    provider: {DSH_ACP_PROVIDER}\n    model: {DSH_ACP_MODEL}\n")), "{patch}");
        assert!(std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap().contains("\"acpModel\": \"deepseek-flash\""));
        assert!(home.path().join(SEEDED_FILE).is_file());
        let again = patch_text(home.path());
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        assert_eq!(patch_text(home.path()), again);
        std::fs::write(home.path().join("cordis.patch.yml"), "mine").unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        assert_eq!(patch_text(home.path()), "mine");
        for left in ["[]\n", "# only a comment\n"] {
            std::fs::write(home.path().join("cordis.patch.yml"), left).unwrap();
            seed_dsh_patch_at(home.path(), 500_000).unwrap();
            assert_eq!(patch_text(home.path()), left);
        }
    }

    #[test]
    fn dsh_seeds_a_ratio_into_an_existing_session_log_and_keeps_a_persons_ratio() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("cordis.patch.yml"), DSH_NO_SESSION_LOG).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let patch = patch_text(home.path());
        assert_eq!(patch.matches("- id: session-log-deepseek").count(), 1);
        assert_eq!(floor_at(&patch), 600_000);
        let hand = "- id: compaction-basic\n  config:\n    thresholdRatio: 0.9\n";
        std::fs::write(home.path().join("cordis.patch.yml"), hand).unwrap();
        std::fs::remove_file(home.path().join(SEEDED_FILE)).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let kept = patch_text(home.path());
        assert!(kept.starts_with(hand), "a person's ratio is kept: {kept}");
        assert!(kept.contains(&format!("- id: acp\n  config:\n    provider: {DSH_ACP_PROVIDER}\n    model: {DSH_ACP_MODEL}\n")), "{kept}");
        let sidecar = std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap();
        assert!(sidecar.contains("acpModel") && !sidecar.contains("thresholdRatio") && !sidecar.contains("retainRatio"), "{sidecar}");
    }

    #[test]
    fn dsh_updates_its_own_ratio_and_drops_it_when_compact_at_is_zero() {
        let home = tempfile::tempdir().unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        seed_dsh_patch_at(home.path(), 500_000).unwrap();
        assert_eq!(floor_at(&patch_text(home.path())), 500_000);
        let sidecar = std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap();
        assert!(sidecar.contains("thresholdRatio"));
        seed_dsh_patch_at(home.path(), 0).unwrap();
        let patch = patch_text(home.path());
        assert!(patch.contains("- id: session-log-deepseek"));
        assert!(!patch.contains("compaction-basic"));
        assert!(patch.contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"), "{patch}");
        let sidecar = std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap();
        assert!(sidecar.contains("acpModel") && !sidecar.contains("thresholdRatio"), "{sidecar}");
        let fresh = tempfile::tempdir().unwrap();
        seed_dsh_patch_at(fresh.path(), 0).unwrap();
        assert!(!patch_text(fresh.path()).contains("thresholdRatio"));
        assert!(patch_text(fresh.path()).contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"));
        assert!(std::fs::read_to_string(fresh.path().join(SEEDED_FILE)).unwrap().contains("acpModel"));
    }

    #[test]
    fn dsh_keeps_a_persons_other_keys_and_leaves_a_retention_it_would_reject() {
        let home = tempfile::tempdir().unwrap();
        let user = "- id: compaction-basic\n  config:\n    summarizationProvider: deepseek\n    retainRatio: 0.1\n";
        std::fs::write(home.path().join("cordis.patch.yml"), user).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let patch = patch_text(home.path());
        assert!(patch.contains("summarizationProvider: deepseek"));
        assert!(patch.contains("retainRatio: 0.1"));
        assert_eq!(floor_at(&patch), 600_000);
        let sidecar = std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap();
        assert!(!sidecar.contains("retainRatio"));
        let blocked = "- id: compaction-basic\n  config:\n    retainRatio: 0.9\n";
        std::fs::write(home.path().join("cordis.patch.yml"), blocked).unwrap();
        std::fs::remove_file(home.path().join(SEEDED_FILE)).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let after_blocked = patch_text(home.path());
        assert!(after_blocked.starts_with(blocked), "the rejected retention is left alone: {after_blocked}");
        assert!(after_blocked.contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"));
        let tokens = "- id: compaction-basic\n  config:\n    retainTokens: 1000\n";
        std::fs::write(home.path().join("cordis.patch.yml"), tokens).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let after_tokens = patch_text(home.path());
        assert!(after_tokens.starts_with(tokens), "{after_tokens}");
        assert!(after_tokens.contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"));
        let shaped = "- id: compaction-basic\n  config: { thresholdRatio: 0.5 }\n";
        std::fs::write(home.path().join("cordis.patch.yml"), shaped).unwrap();
        seed_dsh_patch_at(home.path(), 600_000).unwrap();
        let after_shaped = patch_text(home.path());
        assert!(after_shaped.starts_with(shaped), "{after_shaped}");
        assert!(after_shaped.contains("- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-flash\n"));
    }

    #[test]
    fn dsh_seeds_the_current_model_for_its_acp_profile_once_and_keeps_a_persons_own_model() {
        let home = tempfile::tempdir().unwrap();
        seed_dsh_patch_at(home.path(), 0).unwrap();
        let patch = patch_text(home.path());
        assert!(patch.contains(&format!("{ACP_COMMENT}\n- id: acp\n  config:\n    provider: {DSH_ACP_PROVIDER}\n    model: {DSH_ACP_MODEL}\n")), "{patch}");
        let sidecar = std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap();
        assert!(sidecar.contains("\"acpModel\": \"deepseek-flash\""), "{sidecar}");
        seed_dsh_patch_at(home.path(), 0).unwrap();
        assert_eq!(patch_text(home.path()).matches("- id: acp").count(), 1, "written once");
        // AgentMux's own earlier seed is updated to the current model.
        let old = "- id: session-log-deepseek\n  config:\n    enabled: false\n- id: acp\n  config:\n    provider: deepseek-official\n    model: deepseek-v4-flash\n";
        std::fs::write(home.path().join("cordis.patch.yml"), old).unwrap();
        std::fs::write(home.path().join(SEEDED_FILE), "{\n  \"acpModel\": \"deepseek-v4-flash\"\n}").unwrap();
        seed_dsh_patch_at(home.path(), 0).unwrap();
        let updated = patch_text(home.path());
        assert!(updated.contains("model: deepseek-flash") && !updated.contains("model: deepseek-v4-flash"), "{updated}");
        assert!(std::fs::read_to_string(home.path().join(SEEDED_FILE)).unwrap().contains("\"acpModel\": \"deepseek-flash\""));
        // A person's own acp model is left alone and not recorded as AgentMux's.
        let theirs = format!("- id: acp\n  config:\n    provider: {DSH_ACP_PROVIDER}\n    model: deepseek-v4-pro\n");
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("cordis.patch.yml"), &theirs).unwrap();
        seed_dsh_patch_at(other.path(), 0).unwrap();
        assert_eq!(patch_text(other.path()), theirs);
        assert!(!other.path().join(SEEDED_FILE).exists());
    }

    #[test]
    fn dsh_seeds_a_smaller_retain_ratio_when_the_threshold_would_be_rejected() {
        let home = tempfile::tempdir().unwrap();
        seed_dsh_patch_at(home.path(), 100_000).unwrap();
        let patch = patch_text(home.path());
        assert_eq!(floor_at(&patch), 100_000);
        let retain = seeded_ratio(&patch, "retainRatio").unwrap();
        let threshold = seeded_ratio(&patch, "thresholdRatio").unwrap();
        assert!(retain > 0.0 && retain < threshold, "{retain} under {threshold}");
        assert!(!patch.contains("retainTokens"));
        let with_keys = patch_text(home.path());
        std::fs::write(home.path().join("cordis.patch.yml"), with_keys.replace("retainRatio:", "summarizationProvider: deepseek\n    retainRatio:")).unwrap();
        let edited = patch_text(home.path());
        seed_dsh_patch_at(home.path(), 0).unwrap();
        let left = patch_text(home.path());
        let key_line = |name: &str| left.lines().any(|line| line.trim().starts_with(&format!("{name}:")));
        assert!(left.contains("summarizationProvider: deepseek"));
        assert!(!key_line("thresholdRatio") && !key_line("retainRatio"), "{left}");
        assert!(left.contains("session-log-deepseek"));
        assert_ne!(left, edited);
    }

    #[test]
    fn a_node_older_than_dsh_needs_is_refused_with_both_versions_and_the_rest_go_on() {
        let old = node_too_old("v22.1.0
").expect("too old");
        assert!(old.contains("24.9.0 or later") && old.contains("is 22.1.0.") && old.contains("start the agent again"), "{old}");
        assert!(node_too_old("24.8.9").is_some(), "one patch short");
        assert!(node_too_old("v24.9.0").is_none(), "exactly the minimum");
        assert!(node_too_old("v24.19.0").is_none() && node_too_old("25.0.0").is_none() && node_too_old("v26").is_none());
        assert!(node_too_old("v24.10.0-nightly2025").is_none(), "a suffix after the numbers is ignored");
        assert_eq!(node_too_old("v24").map(|_| ()), Some(()), "24 alone reads as 24.0.0, which is short");
        for unreadable in ["", "node", "vx.y"] {
            assert!(node_too_old(unreadable).is_none(), "{unreadable:?}: dsh decides");
        }
    }

    #[test]
    fn only_dsh_is_checked_and_a_path_with_no_node_goes_on() {
        let empty = tempfile::tempdir().unwrap();
        let env = HashMap::from([("PATH".to_string(), empty.path().to_string_lossy().into_owned())]);
        assert!(check_runtime("dsh", &env).is_ok(), "no node on the PATH: the spawn says so");
        assert!(check_runtime("claude", &env).is_ok());
    }

    #[test]
    fn a_containers_ratio_follows_the_point_and_a_persons_stays() {
        let first = dsh_container_patch(None, 600_000).unwrap();
        assert_eq!(dsh_container_patch(Some(&first), 600_000), None, "the same point changes nothing");
        let lower = dsh_container_patch(Some(&first), 200_000).expect("a new point is written");
        assert_eq!(floor_at(&lower), 200_000);
        let none = dsh_container_patch(Some(&lower), 0).expect("0 takes the ratio out");
        assert!(!none.contains("thresholdRatio"), "{none}");

        let ratio = dsh_compact_seed(200_000).unwrap().0;
        let theirs = lower.replace(&format!("thresholdRatio: {ratio}"), "thresholdRatio: 0.5");
        let kept = dsh_container_patch(Some(&theirs), 300_000).unwrap_or(theirs.clone());
        assert!(kept.contains("thresholdRatio: 0.5"), "{kept}");

        let unrecorded: String = first.lines().filter(|l| !l.starts_with(CONTAINER_SEED)).map(|l| format!("{l}\n")).collect();
        let moved = dsh_container_patch(Some(&unrecorded), 200_000).expect("an earlier start's ratio is AgentMux's");
        assert_eq!(floor_at(&moved), 200_000);
    }

    #[test]
    fn other_providers_and_missing_dirs_write_nothing() {
        let env = HashMap::new();
        prepare("grok", &env, "C:/x", 0);
        prepare("dsh", &env, "C:/x", 0);
        prepare("claude", &env, "C:/x", 0);
    }

    #[test]
    fn dsh_on_windows_fills_an_unset_shell_mode_and_keeps_one_already_set() {
        fn mode(env: &HashMap<String, String>) -> Option<&str> {
            env.get("DSH_PERMISSION_MODE").map(String::as_str)
        }
        let mut unset = HashMap::new();
        fill_unset_windows_shell_mode(&mut unset, true);
        assert_eq!(mode(&unset), Some("danger-full-access"));
        for kept in ["workspace-write", "read-only", "danger-full-access"] {
            let mut set = HashMap::from([("DSH_PERMISSION_MODE".to_string(), kept.to_string())]);
            fill_unset_windows_shell_mode(&mut set, true);
            assert_eq!(mode(&set), Some(kept), "{kept}");
        }
        let mut other_host = HashMap::new();
        fill_unset_windows_shell_mode(&mut other_host, false);
        assert_eq!(mode(&other_host), None);
        let mut other_host_set = HashMap::from([("DSH_PERMISSION_MODE".to_string(), "workspace-write".to_string())]);
        fill_unset_windows_shell_mode(&mut other_host_set, false);
        assert_eq!(mode(&other_host_set), Some("workspace-write"));

        let mut host = HashMap::new();
        prepare_env("dsh", &mut host).unwrap();
        if cfg!(windows) {
            assert_eq!(mode(&host), Some("danger-full-access"));
        } else {
            assert_eq!(mode(&host), None);
        }
        for provider in ["grok", "pi", "opencode"] {
            let mut env = HashMap::new();
            prepare_env(provider, &mut env).unwrap();
            assert!(!env.contains_key("DSH_PERMISSION_MODE"), "{provider}");
        }
    }
}
