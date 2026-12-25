// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude Code's own next-prompt suggestion, for the turns the person typed.
//!
//! The CLI makes it after a turn, as one more request that reads the whole conversation. So it is off at every
//! other time and switched on only for a turn the person typed, by overriding its environment variable while it
//! runs (`apply_flag_settings`): that stops the request, where its setting only hides the result. Where it can't
//! be switched per turn it stays off, and AgentMux's own suggestion call is used.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use crate::ambient::outcome::record_feedback;
use crate::ambient::purpose::NEXT_PROMPT_SUGGESTION;
use crate::backend::obj::MetaMapType;

/// The CLI's own switch for suggestions. A person who set it keeps what they set: nothing is switched for them.
pub const ENABLE_VAR: &str = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION";
/// Prefix of the `request_id` of the requests that switch it, so an error answering one can be told apart.
const REQUEST_PREFIX: &str = "agentmux-suggest-";
/// The first version known to take `--prompt-suggestions`; an older one would not start with it.
const FIRST_VERSION: (u32, u32, u32) = (2, 1, 287);
/// How long a suggestion is waited for once its turn has ended: a long conversation takes a few seconds, and
/// waiting longer shows the person nothing different. Under the pane's own limit on the request.
const WAIT: Duration = Duration::from_secs(20);
/// This many turns in a row with the switch on and no suggestion is logged as a warning.
const SILENT_RUN: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Turn {
    /// Not switched on for it: AgentMux's own call makes the suggestion.
    Ours,
    /// Switched on; the CLI has not sent one.
    Awaited,
    Arrived(String),
}

/// A pane whose CLI can be switched per turn.
struct Pane {
    on: bool,
    turn: Turn,
    /// Messages written to it: a wait is only for the turn it began on.
    written: u64,
    /// Turns in a row it was on for that brought no suggestion.
    silent: u32,
}

static PANES: LazyLock<Mutex<HashMap<String, Pane>>> = LazyLock::new(Default::default);
/// Whether the suggestion last shown in a pane was the CLI's, for the taken and dismissed counts.
static SHOWN: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);
static CHANGED: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The control request that switches the CLI's suggestions.
fn switch_line(on: bool) -> String {
    let value = if on { "" } else { "false" };
    json!({
        "type": "control_request",
        "request_id": format!("{REQUEST_PREFIX}{}", uuid::Uuid::new_v4()),
        "request": { "subtype": "apply_flag_settings", "settings": { "env": { ENABLE_VAR: value } } },
    })
    .to_string()
}

/// The person's own value of [`ENABLE_VAR`], from the agent's environment or srv's.
fn their_value(env_vars: &HashMap<String, String>) -> Option<String> {
    env_vars
        .get(ENABLE_VAR)
        .cloned()
        .or_else(|| std::env::var(ENABLE_VAR).ok())
}

/// Whether the person turned suggestions off with [`ENABLE_VAR`]: then none is made from either source.
pub fn turned_off(env_vars: &HashMap<String, String>) -> bool {
    their_value(env_vars).is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "false" | "0" | "no" | "off"
        )
    })
}

/// [`turned_off`] for the pane whose meta this is (`cmd:env`).
pub fn turned_off_in(meta: &MetaMapType) -> bool {
    let vars = meta.get("cmd:env").and_then(Value::as_object);
    let vars = vars
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())));
    turned_off(&vars.collect())
}

/// The version of the CLI AgentMux installed, from its path (`…/cli/claude/<version>/…`).
fn installed_version(cli_command: &str) -> Option<(u32, u32, u32)> {
    let path = cli_command.replace('\\', "/");
    let (_, after) = path.split_once("/cli/claude/")?;
    let mut numbers = after
        .split('/')
        .next()?
        .split('.')
        .map(|n| n.parse::<u32>().ok());
    Some((numbers.next()??, numbers.next()??, numbers.next()??))
}

/// Whether a `--settings` of `args` sets environment variables: the switch would replace them.
fn settings_set_env(args: &[String]) -> bool {
    args.windows(2)
        .filter(|w| w[0] == "--settings")
        .map(|w| w[1].as_str())
        .any(|value| {
            let text = if value.trim_start().starts_with('{') {
                value.to_string()
            } else {
                std::fs::read_to_string(value).unwrap_or_default()
            };
            serde_json::from_str::<Value>(&text).is_ok_and(|settings| settings.get("env").is_some())
        })
}

/// Whether this CLI's suggestions can be switched per turn: it takes the control protocol, it is the one AgentMux
/// installed and new enough, and nothing of the person's would be overridden.
fn switchable(cli_command: &str, env_vars: &HashMap<String, String>, args: &[String]) -> bool {
    args.iter().any(|a| a == "--permission-prompt-tool")
        && installed_version(cli_command).is_some_and(|v| v >= FIRST_VERSION)
        && their_value(env_vars).is_none()
        && !settings_set_env(args)
}

/// A CLI process is about to start in `block_id`: the arguments to add to it, none when its suggestions are
/// left alone.
pub fn spawned(
    block_id: &str,
    cli_command: &str,
    env_vars: &HashMap<String, String>,
    args: &[String],
) -> &'static [&'static str] {
    let mut panes = lock(&PANES);
    panes.remove(block_id);
    CHANGED.notify_waiters();
    if !switchable(cli_command, env_vars, args) {
        return &[];
    }
    panes.insert(
        block_id.to_string(),
        Pane {
            on: false,
            turn: Turn::Ours,
            written: 0,
            silent: 0,
        },
    );
    &["--prompt-suggestions", "true"]
}

/// The first line to write to a process that was given those arguments: off until a turn of the person's.
pub fn at_start(block_id: &str) -> Option<String> {
    lock(&PANES)
        .contains_key(block_id)
        .then(|| switch_line(false))
}

/// A message was written to the CLI: the line to write after it, if the switch must change (the CLI reads it when
/// the turn ends). Another sender's message takes the turn also when it only joins one of the person's: the
/// suggestion would then follow the answer to it.
pub fn input_written(block_id: &str, by_person: bool) -> Option<String> {
    let mut panes = lock(&PANES);
    let pane = panes.get_mut(block_id)?;
    pane.written += 1;
    pane.turn = if by_person { Turn::Awaited } else { Turn::Ours };
    CHANGED.notify_waiters();
    let changed = pane.on != by_person;
    pane.on = by_person;
    changed.then(|| switch_line(by_person))
}

/// A frame the CLI wrote: the line to write back, if the switch must go off. Off is the resting state, so it goes
/// off with the turn's `result`, which the CLI has by then decided a suggestion for: a turn it starts by itself
/// (a task's notification) finds it off.
pub fn observe(block_id: &str, frame: &Value) -> Option<String> {
    let mut panes = lock(&PANES);
    let pane = panes.get_mut(block_id)?;
    match frame.get("type").and_then(Value::as_str) {
        Some("result") => {
            return std::mem::replace(&mut pane.on, false).then(|| switch_line(false));
        }
        Some("prompt_suggestion") if pane.turn == Turn::Awaited => {
            let text = frame
                .get("suggestion")
                .and_then(Value::as_str)
                .unwrap_or_default();
            pane.turn = Turn::Arrived(text.to_string());
            CHANGED.notify_waiters();
        }
        // A CLI that refuses the switch is not switched again: it stays as it started, and ours is used.
        Some("control_response") => {
            let field = |name: &str| {
                frame
                    .get("response")
                    .and_then(|r| r.get(name))
                    .and_then(Value::as_str)
            };
            if field("subtype") == Some("error")
                && field("request_id").is_some_and(|id| id.starts_with(REQUEST_PREFIX))
            {
                tracing::warn!(block_id = %block_id, "the CLI refused to switch its suggestions; using ours");
                panes.remove(block_id);
                CHANGED.notify_waiters();
            }
        }
        _ => {}
    }
    None
}

/// The CLI's suggestion for the turn that just ended in `block_id`, given out once. `None` when it was not
/// switched on for it, so AgentMux makes its own; `Some(None)` when it was and none came, which is its answer.
pub async fn for_last_turn(block_id: &str) -> Option<Option<String>> {
    let until = tokio::time::Instant::now() + WAIT;
    let mut asked_at = None;
    loop {
        let changed = CHANGED.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        match lock(&PANES).get_mut(block_id) {
            None => return None,
            Some(pane) => {
                // Another message since: the pane drops this answer, and a later turn's suggestion is not its own.
                if *asked_at.get_or_insert(pane.written) != pane.written {
                    return Some(None);
                }
                match std::mem::replace(&mut pane.turn, Turn::Ours) {
                    Turn::Ours => return None,
                    Turn::Arrived(text) => {
                        pane.silent = 0;
                        count("claude_sent");
                        return Some(Some(text));
                    }
                    Turn::Awaited => pane.turn = Turn::Awaited,
                }
            }
        }
        if tokio::time::timeout_at(until, changed).await.is_err() {
            if let Some(pane) = lock(&PANES).get_mut(block_id) {
                if asked_at == Some(pane.written) {
                    none_came(block_id, pane);
                }
            }
            return Some(None);
        }
    }
}

fn count(label: &'static str) {
    record_feedback(NEXT_PROMPT_SUGGESTION.tag, label);
}

/// A turn it was on for brought nothing. The CLI sends no frame both when it has no suggestion and when it made
/// none, so one such turn tells nothing; a run of them is a switch that does not work.
fn none_came(block_id: &str, pane: &mut Pane) {
    pane.turn = Turn::Ours;
    pane.silent += 1;
    count("claude_nothing");
    if pane.silent >= SILENT_RUN {
        tracing::warn!(block_id = %block_id, in_a_row = pane.silent, "the CLI's suggestions are on and none come");
    }
}

/// A suggestion is returned to the pane: remember whose, for its count.
pub fn shown(block_id: &str, the_clis: bool) {
    lock(&SHOWN).insert(block_id.to_string(), the_clis);
}

/// The count label for how the pane's last suggestion ended, apart for the CLI's.
pub fn counted_as(block_id: &str, label: &'static str) -> &'static str {
    let the_clis = lock(&SHOWN).get(block_id).copied().unwrap_or(false);
    match (the_clis, label) {
        (true, "tab_taken") => "claude_tab_taken",
        (true, "dismissed") => "claude_dismissed",
        _ => label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLI: &str =
        "C:\\Users\\x\\.agentmux\\shared\\cli\\claude\\2.1.354\\node_modules\\.bin\\claude.cmd";

    fn argv() -> Vec<String> {
        vec!["--permission-prompt-tool".to_string(), "stdio".to_string()]
    }

    fn switched(line: Option<String>) -> Option<String> {
        let line: Value = serde_json::from_str(&line?).unwrap();
        Some(
            line["request"]["settings"]["env"][ENABLE_VAR]
                .as_str()
                .unwrap()
                .to_string(),
        )
    }

    fn started(block: &str) {
        assert!(!spawned(block, CLI, &HashMap::new(), &argv()).is_empty());
        assert_eq!(switched(at_start(block)), Some("false".into()));
    }

    fn frame(kind: &str) -> Value {
        json!({ "type": kind })
    }

    #[test]
    fn it_is_on_only_for_a_turn_the_person_typed() {
        started("b-on");
        assert_eq!(switched(input_written("b-on", false)), None, "off already");
        assert_eq!(switched(input_written("b-on", true)), Some(String::new()));
        assert_eq!(switched(input_written("b-on", true)), None, "on already");
        assert_eq!(
            switched(input_written("b-on", false)),
            Some("false".into()),
            "another's message takes the turn"
        );
    }

    #[test]
    fn it_goes_off_with_the_turns_result() {
        started("b-off");
        input_written("b-off", true);
        assert_eq!(
            switched(observe("b-off", &frame("assistant"))),
            None,
            "the turn is running"
        );
        assert_eq!(
            switched(observe("b-off", &frame("result"))),
            Some("false".into())
        );
        assert_eq!(
            switched(observe("b-off", &frame("result"))),
            None,
            "off already"
        );
    }

    #[tokio::test]
    async fn the_pane_is_given_the_clis_suggestion_once_or_told_to_make_its_own() {
        started("b-take");
        assert_eq!(for_last_turn("b-take").await, None);
        input_written("b-take", true);
        observe("b-take", &frame("result"));
        observe(
            "b-take",
            &json!({ "type": "prompt_suggestion", "suggestion": "run the tests" }),
        );
        assert_eq!(
            for_last_turn("b-take").await,
            Some(Some("run the tests".into()))
        );
        assert_eq!(for_last_turn("b-take").await, None, "given out once");
        input_written("b-take", false);
        assert_eq!(for_last_turn("b-take").await, None);
        assert_eq!(for_last_turn("no-such-pane").await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn turns_that_bring_nothing_are_counted_until_one_does() {
        started("b-silent");
        let silent = || lock(&PANES)["b-silent"].silent;
        for n in 1..=2 {
            input_written("b-silent", true);
            observe("b-silent", &frame("result"));
            assert_eq!(for_last_turn("b-silent").await, Some(None));
            assert_eq!(silent(), n);
        }
        input_written("b-silent", true);
        observe(
            "b-silent",
            &json!({ "type": "prompt_suggestion", "suggestion": "push it" }),
        );
        assert_eq!(
            for_last_turn("b-silent").await,
            Some(Some("push it".into()))
        );
        assert_eq!(silent(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_does_not_take_a_later_turns_suggestion() {
        started("b-later");
        input_written("b-later", true);
        observe("b-later", &frame("result"));
        let earlier = tokio::spawn(for_last_turn("b-later"));
        tokio::task::yield_now().await;
        input_written("b-later", true);
        observe(
            "b-later",
            &json!({ "type": "prompt_suggestion", "suggestion": "the later one" }),
        );
        assert_eq!(earlier.await.unwrap(), Some(None));
        assert_eq!(
            for_last_turn("b-later").await,
            Some(Some("the later one".into()))
        );
    }

    #[test]
    fn a_cli_that_cant_be_switched_is_left_alone() {
        let none = HashMap::new();
        let older = CLI.replace("2.1.354", "2.1.200");
        assert!(spawned("b-1", &older, &none, &argv()).is_empty());
        assert!(
            spawned("b-1", "claude", &none, &argv()).is_empty(),
            "not the one AgentMux installed"
        );
        assert!(
            spawned("b-1", CLI, &none, &[]).is_empty(),
            "no control protocol to switch it through"
        );
        let theirs = HashMap::from([(ENABLE_VAR.to_string(), "false".to_string())]);
        assert!(spawned("b-1", CLI, &theirs, &argv()).is_empty());
        assert!(turned_off(&theirs));
        let mut args = argv();
        args.extend(["--settings".to_string(), r#"{"env":{"A":"1"}}"#.to_string()]);
        assert!(
            spawned("b-1", CLI, &none, &args).is_empty(),
            "their settings' env would be replaced"
        );
        assert_eq!(input_written("b-1", true), None);
        assert_eq!(at_start("b-1"), None);
    }

    #[test]
    fn a_cli_that_refuses_the_switch_is_not_switched_again() {
        started("b-refused");
        let line: Value = serde_json::from_str(&input_written("b-refused", true).unwrap()).unwrap();
        let refused = json!({ "type": "control_response", "response": { "subtype": "error", "request_id": line["request_id"] } });
        observe("b-refused", &refused);
        assert_eq!(input_written("b-refused", false), None);
    }

    #[test]
    fn taken_and_dismissed_are_counted_apart_for_the_clis() {
        shown("b-count", true);
        assert_eq!(counted_as("b-count", "tab_taken"), "claude_tab_taken");
        shown("b-count", false);
        assert_eq!(counted_as("b-count", "dismissed"), "dismissed");
    }
}
