// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `--prompt-suggestions` for a Claude Code CLI that documents the flag.
//!
//! The same rules are in `frontend/app/view/agent/prompt-suggestions.ts`.
//! Print or SDK mode is `--output-format stream-json` and `--verbose`, plus
//! `-p`/`--print` or `--input-format stream-json`. The bare flag is the
//! preset (on). An explicit value is left alone by `with_prompt_suggestions`.
//! `for_started_cli` asks when the pane is on screen and `agent:promptsuggestions`
//! is on, and a stale `false` becomes the bare flag. The setting off, or a pane
//! that is not on screen, forces the flag and `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION`
//! off on a new enough CLI and drops the flag from an older one. A missing
//! version keeps the argv. Only the first word of a version is read, so a name
//! after the number still counts. A version that is short or below 2.1.354
//! does not get the flag.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::backend::obj::{meta_get_bool, meta_get_string, Block, Client, MetaMapType, Tab, Window, Workspace};
use crate::backend::storage::store::Store;

pub const SINCE: &str = "2.1.354";
pub const FLAG: &str = "--prompt-suggestions";
pub const META_CLI_VERSION: &str = "agent:cli_version";
pub const PROMPT_SUGGESTION_ENV: &str = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION";
/// The person's own value, kept while the setting forces the variable off.
/// `{ "value": null }` means they had not set it.
pub const PROMPT_SUGGESTION_HELD: &str = "agent:prompt_suggestion_held";
const SETTING: &str = "agent:promptsuggestions";
/// The same key as `persist_subscriber::parked::PARKED_META_KEY`.
const PARKED_META_KEY: &str = "agent:parked";

static CONFIG: OnceLock<Arc<crate::backend::wconfig::ConfigState>> = OnceLock::new();

/// Attach the live settings (bootstrap), so a start can read `agent:promptsuggestions`.
pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

/// On unless the person turned `agent:promptsuggestions` off. Unset settings stay on.
fn suggestions_wanted() -> bool {
    CONFIG.get().and_then(|config| config.extra_bool(SETTING)).unwrap_or(true)
}

fn version_triple(version: &str) -> Option<(u64, u64, u64)> {
    let token = version.split_whitespace().next().unwrap_or("");
    let core = token.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn version_at_least(version: &str, floor: &str) -> bool {
    let (Some(got), Some(need)) = (version_triple(version), version_triple(floor)) else {
        return false;
    };
    got >= need
}

fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let prefixed = format!("{name}=");
    for (i, arg) in args.iter().enumerate() {
        if arg == name {
            return args.get(i + 1).map(String::as_str);
        }
        if let Some(value) = arg.strip_prefix(&prefixed) {
            return Some(value);
        }
    }
    None
}

fn flag_present(args: &[String]) -> bool {
    args.iter().any(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}=")))
}

pub fn accepts(args: &[String]) -> bool {
    let verbose = args.iter().any(|arg| arg == "--verbose");
    let format = flag_value(args, "--output-format");
    let input = flag_value(args, "--input-format");
    let print = args.iter().any(|arg| arg == "-p" || arg == "--print");
    verbose && format == Some("stream-json") && (print || input == Some("stream-json"))
}

pub fn with_prompt_suggestions(mut args: Vec<String>, version: Option<&str>) -> Vec<String> {
    if flag_present(&args) || !accepts(&args) || !version.is_some_and(|v| version_at_least(v, SINCE)) {
        return args;
    }
    args.push(FLAG.to_string());
    args
}

/// Add the flag from the version recorded at launch. Never removes one.
pub fn apply_recorded(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let version = meta_get_string(meta, META_CLI_VERSION, "");
    if version.is_empty() {
        return args;
    }
    with_prompt_suggestions(args, Some(&version))
}

/// One list, case ignored, matching the window. `Some(false)` is an off word.
fn suggestion_word(word: &str) -> Option<bool> {
    match word.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn is_bool_word(word: &str) -> bool {
    suggestion_word(word).is_some()
}

fn strip_flag(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == FLAG {
            i += 1;
            if i < args.len() && is_bool_word(&args[i]) {
                i += 1;
            }
            continue;
        }
        if args[i].starts_with(&format!("{FLAG}=")) {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

/// `.../cli/claude/<semver>/node_modules/.bin/claude` (either slash). A path
/// with no version segment, such as a channel install that stops at `claude/`,
/// is not a managed pin.
fn managed_pin_version(cmd: &str) -> Option<String> {
    let normalized = cmd.replace('\\', "/");
    let marker = "/cli/claude/";
    let at = normalized.rfind(marker)?;
    let rest = &normalized[at + marker.len()..];
    let mut parts = rest.split('/');
    let version = parts.next()?;
    if parts.next() != Some("node_modules") {
        return None;
    }
    version_triple(version)?;
    Some(version.split(['-', '+']).next().unwrap_or(version).to_string())
}

/// What a start needs from the pane and from settings. `held` is the person's
/// own variable: `Some(None)` means they had not set it. `version` is
/// `agent:cli_version`, used only when the path is not a managed pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestionStart {
    pub shown: bool,
    pub wanted: bool,
    pub held: Option<Option<String>>,
    pub version: Option<String>,
}

impl SuggestionStart {
    /// The held value as `apply_start_env` takes it.
    pub fn held_value(&self) -> Option<Option<&str>> {
        match &self.held {
            None => None,
            Some(None) => Some(None),
            Some(Some(value)) => Some(Some(value.as_str())),
        }
    }
}

/// The pin's version wins over `recorded`. A missing version keeps the argv,
/// so an unknown CLI is not given a flag it may reject. `wanted` is the
/// `agent:promptsuggestions` setting. A hidden pane forces the flag off even
/// when the setting is on.
pub fn for_started_cli(
    cmd: &str,
    args: Vec<String>,
    shown: bool,
    wanted: bool,
    recorded: Option<&str>,
) -> Vec<String> {
    let pin = managed_pin_version(cmd);
    for_started_version(pin.as_deref().or(recorded), args, shown, wanted)
}

/// The same decision as [`for_started_cli`] when the version is already known.
/// A container start passes its provider pin here, ahead of any recorded version.
/// `None` leaves the argv.
pub fn for_started_version(
    version: Option<&str>,
    args: Vec<String>,
    shown: bool,
    wanted: bool,
) -> Vec<String> {
    let Some(version) = version else {
        return args;
    };
    let stripped = strip_flag(args);
    if shown && wanted {
        return with_prompt_suggestions(stripped, Some(version));
    }
    push_off_when_accepted(version, stripped)
}

fn push_off_when_accepted(version: &str, mut args: Vec<String>) -> Vec<String> {
    if accepts(&args) && version_at_least(version, SINCE) {
        args.push(FLAG.to_string());
        args.push("false".to_string());
    }
    args
}

/// Force the variable off when the pane is hidden or the setting is off.
/// When both ask for a suggestion, a held value is restored. `Some(None)`
/// means the person had not set it, so the variable becomes `true`.
/// `Some(Some(value))` writes that value, including an empty one. No held
/// marker leaves the map as it is.
pub fn apply_start_env(
    env: &mut HashMap<String, String>,
    shown: bool,
    wanted: bool,
    held: Option<Option<&str>>,
) {
    if !shown || !wanted {
        env.insert(PROMPT_SUGGESTION_ENV.to_string(), "false".to_string());
        return;
    }
    match held {
        None => {}
        Some(None) => {
            env.remove(PROMPT_SUGGESTION_ENV);
            env.insert(PROMPT_SUGGESTION_ENV.to_string(), "true".to_string());
        }
        Some(Some(value)) => {
            env.insert(PROMPT_SUGGESTION_ENV.to_string(), value.to_string());
        }
    }
}

/// One read of the pane's saved marker and recorded version, plus whether it
/// is on screen and whether the setting asks for a suggestion.
pub fn start_facts(store: Option<&Store>, block_id: &str) -> SuggestionStart {
    let saved = store.and_then(|store| store.get::<Block>(block_id).ok().flatten());
    let (held, version) = match &saved {
        Some(block) => (held_from_meta(&block.meta), recorded_version(&block.meta)),
        None => (None, None),
    };
    SuggestionStart {
        shown: pane_shown(store, block_id),
        wanted: suggestions_wanted(),
        held,
        version,
    }
}

fn held_from_meta(meta: &MetaMapType) -> Option<Option<String>> {
    let value = meta.get(PROMPT_SUGGESTION_HELD)?.as_object()?.get("value")?;
    if value.is_null() {
        return Some(None);
    }
    value.as_str().map(|text| Some(text.to_string()))
}

fn recorded_version(meta: &MetaMapType) -> Option<String> {
    let version = meta_get_string(meta, META_CLI_VERSION, "");
    (!version.is_empty()).then_some(version)
}

/// Whether this block's pane is on screen: it sits in a tab of a workspace an
/// open window shows. Parked, in a tab no window shows, or missing is not.
pub fn pane_shown(store: Option<&Store>, block_id: &str) -> bool {
    let Some(store) = store else {
        return false;
    };
    let Ok(Some(block)) = store.get::<Block>(block_id) else {
        return false;
    };
    if meta_get_bool(&block.meta, PARKED_META_KEY, false) {
        return false;
    }
    tab_on_screen(store, &block.parentoref)
}

fn tab_on_screen(store: &Store, parent: &str) -> bool {
    let Some(tab_id) = parent.strip_prefix("tab:") else {
        return false;
    };
    if store.get::<Tab>(tab_id).ok().flatten().is_none() {
        return false;
    }
    let Some(workspace_id) = workspace_of_tab(store, tab_id) else {
        return false;
    };
    window_shows(store, &workspace_id)
}

fn workspace_of_tab(store: &Store, tab_id: &str) -> Option<String> {
    store
        .get_all::<Workspace>()
        .ok()?
        .into_iter()
        .find(|workspace| tab_holds(workspace, tab_id))
        .map(|workspace| workspace.oid)
}

fn tab_holds(workspace: &Workspace, tab_id: &str) -> bool {
    workspace.tabids.iter().any(|id| id == tab_id) || workspace.pinnedtabids.iter().any(|id| id == tab_id)
}

fn window_shows(store: &Store, workspace_id: &str) -> bool {
    let Some(client) = store.get_all::<Client>().ok().and_then(|clients| clients.into_iter().next()) else {
        return false;
    };
    client.windowids.iter().any(|id| {
        store.get::<Window>(id).ok().flatten().is_some_and(|window| window.workspaceid == workspace_id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print_args() -> Vec<String> {
        ["-p", "--output-format", "stream-json", "--verbose"].into_iter().map(str::to_string).collect()
    }

    #[test]
    fn a_new_enough_print_launch_gains_the_flag_once() {
        let once = with_prompt_suggestions(print_args(), Some("2.1.354"));
        assert_eq!(once.last().map(String::as_str), Some(FLAG));
        assert_eq!(with_prompt_suggestions(once.clone(), Some("2.1.400")), once);
        let named = with_prompt_suggestions(print_args(), Some("2.1.354 (Claude Code)"));
        assert_eq!(named.last().map(String::as_str), Some(FLAG));
    }

    #[test]
    fn an_older_or_unknown_version_and_an_explicit_off_stay_unchanged() {
        let args = print_args();
        assert_eq!(with_prompt_suggestions(args.clone(), Some("2.1.353")), args);
        assert_eq!(with_prompt_suggestions(args.clone(), Some("latest")), args);
        assert_eq!(with_prompt_suggestions(args.clone(), None), args);
        let mut off = args.clone();
        off.push(FLAG.to_string());
        off.push("false".to_string());
        assert_eq!(with_prompt_suggestions(off.clone(), Some("2.1.354")), off);
    }

    #[test]
    fn a_managed_pin_version_wins_over_the_argv() {
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let mut flagged = print_args();
        flagged.push(FLAG.to_string());
        assert!(!for_started_cli(old, flagged, true, true, None).iter().any(|a| a == FLAG));
        assert!(for_started_cli(new, print_args(), true, true, None).iter().any(|a| a == FLAG));
        let system = r"C:\Program Files\claude\claude.cmd";
        let kept = print_args();
        assert_eq!(for_started_cli(system, kept.clone(), true, true, None), kept);
        let channel = r"C:\Users\u\.agentmux\channels\local-main-x\cli\claude\node_modules\.bin\claude.cmd";
        assert_eq!(for_started_cli(channel, kept.clone(), true, true, None), kept);
    }

    #[test]
    fn a_capitalized_false_is_removed_with_the_flag() {
        let mut args = print_args();
        args.push(FLAG.to_string());
        args.push("False".to_string());
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let kept = for_started_cli(new, args.clone(), true, false, None);
        assert!(!kept.iter().any(|arg| arg == "False"));
        assert_eq!(kept[kept.len() - 2], FLAG);
        assert_eq!(kept.last().map(String::as_str), Some("false"));
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let dropped = for_started_cli(old, args, true, false, None);
        assert!(!dropped.iter().any(|arg| arg == "False" || arg == FLAG || arg.starts_with(&format!("{FLAG}="))));
    }

    #[test]
    fn an_explicit_off_stays_off_on_a_new_pin_and_is_removed_from_an_old_one() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let mut off = print_args();
        off.push(FLAG.to_string());
        off.push("false".to_string());
        let kept = for_started_cli(new, off.clone(), true, false, None);
        assert_eq!(kept[kept.len() - 2], FLAG);
        assert_eq!(kept.last().map(String::as_str), Some("false"));
        assert_eq!(kept.iter().filter(|arg| *arg == FLAG).count(), 1);
        assert!(!for_started_cli(old, off, true, false, None).iter().any(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}="))));
    }

    #[test]
    fn a_start_with_no_pane_forces_the_flag_off_when_the_version_is_new_enough() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let mut bare = print_args();
        bare.push(FLAG.to_string());
        let hidden = for_started_cli(new, bare.clone(), false, true, None);
        assert_eq!(hidden[hidden.len() - 2], FLAG);
        assert_eq!(hidden.last().map(String::as_str), Some("false"));
        assert!(!for_started_cli(old, bare.clone(), false, true, None).iter().any(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}="))));
        let from_pin = for_started_version(Some("2.1.354"), print_args(), false, true);
        assert_eq!(from_pin.last().map(String::as_str), Some("false"));
        let shown = for_started_version(Some("2.1.354"), print_args(), true, true);
        assert_eq!(shown.last().map(String::as_str), Some(FLAG));
        let system = r"C:\Program Files\claude\claude.cmd";
        assert_eq!(for_started_cli(system, bare.clone(), false, true, None), bare);
        assert_eq!(for_started_version(None, bare, false, true), bare);
    }

    #[test]
    fn a_start_with_no_pane_forces_the_variable_off_and_a_shown_pane_leaves_it() {
        let mut hidden = HashMap::from([("KEEP".to_string(), "1".to_string()), (PROMPT_SUGGESTION_ENV.to_string(), "true".to_string())]);
        apply_start_env(&mut hidden, false, true, None);
        assert_eq!(hidden.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some("false"));
        assert_eq!(hidden.get("KEEP").map(String::as_str), Some("1"));
        let mut shown = HashMap::from([(PROMPT_SUGGESTION_ENV.to_string(), "true".to_string())]);
        apply_start_env(&mut shown, true, true, None);
        assert_eq!(shown.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some("true"));
        let mut absent = HashMap::new();
        apply_start_env(&mut absent, true, true, None);
        assert!(!absent.contains_key(PROMPT_SUGGESTION_ENV));
    }

    #[test]
    fn a_shown_pane_with_the_setting_off_forces_the_flag_and_the_variable_off() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let mut bare = print_args();
        bare.push(FLAG.to_string());
        let off = for_started_cli(new, bare, true, false, None);
        assert_eq!(off[off.len() - 2], FLAG);
        assert_eq!(off.last().map(String::as_str), Some("false"));
        let mut env = HashMap::from([(PROMPT_SUGGESTION_ENV.to_string(), "true".to_string())]);
        apply_start_env(&mut env, true, false, None);
        assert_eq!(env.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some("false"));
    }

    #[test]
    fn a_stale_off_comes_back_when_the_setting_is_on_and_nothing_was_held() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let mut args = print_args();
        args.push(FLAG.to_string());
        args.push("false".to_string());
        let on = for_started_cli(new, args, true, true, None);
        assert_eq!(on.last().map(String::as_str), Some(FLAG));
        assert!(!on.iter().any(|arg| arg == "false"));
        let mut env = HashMap::from([(PROMPT_SUGGESTION_ENV.to_string(), "false".to_string())]);
        apply_start_env(&mut env, true, true, Some(None));
        assert_eq!(env.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some("true"));
    }

    #[test]
    fn a_persons_own_false_stays_when_the_setting_comes_back_on() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let mut args = print_args();
        args.push(FLAG.to_string());
        args.push("false".to_string());
        let on = for_started_cli(new, args, true, true, None);
        assert_eq!(on.last().map(String::as_str), Some(FLAG));
        let mut env = HashMap::from([(PROMPT_SUGGESTION_ENV.to_string(), "false".to_string())]);
        apply_start_env(&mut env, true, true, Some(Some("false")));
        assert_eq!(env.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some("false"));
        let mut empty = HashMap::from([(PROMPT_SUGGESTION_ENV.to_string(), "true".to_string())]);
        apply_start_env(&mut empty, true, true, Some(Some("")));
        assert_eq!(empty.get(PROMPT_SUGGESTION_ENV).map(String::as_str), Some(""));
    }

    #[test]
    fn a_recorded_version_is_used_only_when_the_path_is_not_a_pin() {
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let pinned = for_started_cli(old, print_args(), true, true, Some("2.1.400"));
        assert!(!pinned.iter().any(|arg| arg == FLAG));
        let system = r"C:\Program Files\claude\claude.cmd";
        let gained = for_started_cli(system, print_args(), true, true, Some("2.1.354 (Claude Code)"));
        assert_eq!(gained.last().map(String::as_str), Some(FLAG));
        let mut stale = print_args();
        stale.push(FLAG.to_string());
        stale.push("false".to_string());
        assert_eq!(for_started_version(None, stale.clone(), true, true), stale);
    }

    fn seeded_agent() -> (Store, String) {
        let store = Store::open_in_memory().expect("memory store");
        crate::backend::wcore::ensure_initial_data(&store).expect("seed");
        let agent = store
            .get_all::<Block>()
            .expect("blocks")
            .into_iter()
            .find(|block| block.meta.get("view").and_then(|value| value.as_str()) == Some("agent"))
            .expect("agent block");
        (store, agent.oid)
    }

    #[test]
    fn a_seeded_pane_is_shown_until_it_is_parked_or_no_window_shows_it() {
        let (store, id) = seeded_agent();
        assert!(pane_shown(Some(&store), &id));
        assert!(!pane_shown(None, &id));
        assert!(!pane_shown(Some(&store), "missing"));
        let mut block = store.get::<Block>(&id).expect("read").expect("block");
        block.meta.insert(PARKED_META_KEY.to_string(), serde_json::json!(true));
        store.update(&mut block).expect("park");
        assert!(!pane_shown(Some(&store), &id));
        block.meta.remove(PARKED_META_KEY);
        store.update(&mut block).expect("unpark");
        let mut client = store.get_all::<Client>().expect("clients").into_iter().next().expect("client");
        client.windowids.clear();
        store.update(&mut client).expect("close windows");
        assert!(!pane_shown(Some(&store), &id));
    }

    #[test]
    fn start_facts_reads_the_held_marker_and_the_recorded_version() {
        let (store, id) = seeded_agent();
        let mut block = store.get::<Block>(&id).expect("read").expect("block");
        block.meta.insert(META_CLI_VERSION.to_string(), serde_json::json!("2.1.354 (Claude Code)"));
        block.meta.insert(PROMPT_SUGGESTION_HELD.to_string(), serde_json::json!({ "value": null }));
        store.update(&mut block).expect("save");
        let facts = start_facts(Some(&store), &id);
        assert!(facts.shown);
        assert!(facts.wanted);
        assert_eq!(facts.held, Some(None));
        assert_eq!(facts.version.as_deref(), Some("2.1.354 (Claude Code)"));
        assert_eq!(facts.held_value(), Some(None));
        block.meta.insert(PROMPT_SUGGESTION_HELD.to_string(), serde_json::json!({ "value": "false" }));
        store.update(&mut block).expect("save held");
        let again = start_facts(Some(&store), &id);
        assert_eq!(again.held, Some(Some("false".to_string())));
        assert!(!start_facts(None, &id).shown);
    }
}
