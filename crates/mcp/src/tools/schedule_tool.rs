// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Schedule: one tool for prompts injected on a schedule, with an `action`
//! (docs/specs/SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15.md §4.2, slice S3). It
//! replaces the five Cron* tools and the three Loop* tools: `create` with
//! `cron` is a persistent job (cron.rs), with `every` a loop that lives as long
//! as this agent's session (loops.rs). Their handlers run unchanged.

use super::*;

pub(super) const ACTIONS: &[&str] = &["create", "list", "pause", "resume", "delete", "history", "run_now", "report"];

/// Loops are named `loop-<n>` (loops.rs); everything else is a cron job id.
fn is_loop_id(id: &str) -> bool {
    id.starts_with("loop-")
}

/// `create` parameters only a cron job takes, and only a loop takes.
const CRON_ONLY: &[&str] = &["name", "max_fires", "max_age_secs", "catch_up", "tz", "policy", "template", "params"];
const LOOP_ONLY: &[&str] = &["max_iterations", "immediate"];

/// A parameter of the other kind is an error, not dropped: `max_fires` on a
/// loop would otherwise leave it running without limit.
fn refuse_other_kinds(args: &serde_json::Map<String, Value>, kind: &str, others: &[&str]) -> Result<()> {
    let given: Vec<&str> = others.iter().copied().filter(|k| args.contains_key(*k)).collect();
    if !given.is_empty() {
        anyhow::bail!(
            "Schedule create with {kind} doesn't take {}: {} to {}",
            given.join(", "),
            if given.len() == 1 { "it belongs" } else { "they belong" },
            if kind == "cron" { "a loop (every)" } else { "a trigger on a cron schedule (cron)" }
        );
    }
    Ok(())
}

/// The handler for an action, and its arguments as that handler takes them.
pub(super) fn route(arguments: &Value) -> Result<(&'static str, Value)> {
    let action = arguments.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let mut args = match arguments {
        Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    args.remove("action");
    let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let rename = |args: &mut serde_json::Map<String, Value>, ours: &str, theirs: &str| {
        if let Some(v) = args.remove(ours) {
            args.insert(theirs.to_string(), v);
        }
    };
    let tool = match action {
        // A job that runs a drone: the trigger is a cron schedule or an event, and what runs is the drone, not a prompt.
        "create" if args.contains_key("drone_id") => {
            let refused: Vec<&str> = ["every", "prompt", "to", "max_fires", "max_age_secs", "catch_up", "template", "params", "max_iterations", "immediate"]
                .into_iter()
                .filter(|k| args.contains_key(*k))
                .collect();
            if !refused.is_empty() {
                anyhow::bail!("Schedule create with drone_id doesn't take {}: a drone trigger takes name, cron or event, tz and policy", refused.join(", "));
            }
            if args.contains_key("cron") == args.contains_key("event") {
                anyhow::bail!("Schedule create with drone_id needs exactly one of cron (a schedule) or event (what starts it: {{source, filter}})");
            }
            rename(&mut args, "cron", "expression");
            "CronCreate"
        }
        "create" => match (args.contains_key("cron"), args.contains_key("every")) {
            (true, false) => {
                refuse_other_kinds(&args, "cron", LOOP_ONLY)?;
                rename(&mut args, "cron", "expression");
                "CronCreate"
            }
            (false, true) => {
                refuse_other_kinds(&args, "every", CRON_ONLY)?;
                rename(&mut args, "every", "interval");
                "Loop"
            }
            _ => anyhow::bail!(
                "Schedule create needs exactly one of cron (a persistent trigger on a cron schedule, UTC unless tz says otherwise) or every \
                 (a loop for as long as this session lasts)"
            ),
        },
        "list" => "list",
        "pause" | "resume" if is_loop_id(&id) => {
            anyhow::bail!("Schedule: a loop can't be paused; delete it and create it again")
        }
        "pause" => "CronPause",
        "resume" => "CronResume",
        "delete" if is_loop_id(&id) => {
            rename(&mut args, "id", "loop_id");
            "LoopStop"
        }
        "delete" => "CronDelete",
        // A loop writes no runs (jobs spec §3.2): it belongs to one session.
        "history" | "run_now" if is_loop_id(&id) => {
            anyhow::bail!("Schedule: a loop keeps no run history and can't be run now; only a trigger can")
        }
        "history" => "CronHistory",
        "run_now" => "CronRunNow",
        "report" => "CronReport",
        "" => anyhow::bail!("Schedule: missing required parameter: action (one of {})", ACTIONS.join(", ")),
        other => anyhow::bail!("Schedule: unknown action {other:?}: use one of {}", ACTIONS.join(", ")),
    };
    Ok((tool, Value::Object(args)))
}

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Schedule" => {
            let (tool, args) = route(arguments)?;
            match tool {
                // Both kinds in one answer: cron jobs, then this session's loops.
                // The loops live in this process, so srv being unreachable
                // doesn't hide them.
                "list" => {
                    // One id asks for one thing: a loop's is only among the loops, a trigger's only among the triggers.
                    match args.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                        Some(id) if is_loop_id(id) => return loops::call("LoopList", &args, cx).await,
                        Some(_) => return cron::call("CronList", &args, cx).await,
                        None => {}
                    }
                    let jobs = cron::call("CronList", &args, cx)
                        .await
                        .unwrap_or_else(|e| format!("unavailable: {e:#}"));
                    let loops = loops::call("LoopList", &args, cx).await?;
                    Ok(format!("drone triggers:\n{jobs}\n\nloops (this session):\n{loops}"))
                }
                "Loop" | "LoopStop" => loops::call(tool, &args, cx).await,
                _ => cron::call(tool, &args, cx).await,
            }
        }
        _ => Err(not_in_family()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drone_job_takes_a_drone_and_one_trigger_and_no_prompt() {
        let (tool, args) = route(&json!({ "action": "create", "drone_id": "d1", "cron": "0 9 * * 1-5", "name": "n" })).unwrap();
        assert_eq!((tool, args["expression"].as_str(), args["drone_id"].as_str()), ("CronCreate", Some("0 9 * * 1-5"), Some("d1")));
        let (tool, args) = route(&json!({ "action": "create", "drone_id": "d1", "event": { "source": "webhook_local" }, "name": "n" })).unwrap();
        assert_eq!((tool, args["event"]["source"].as_str()), ("CronCreate", Some("webhook_local")));
        for bad in [json!({ "prompt": "p" }), json!({ "to": "a" }), json!({ "every": "5m" }), json!({ "max_fires": 3 })] {
            let mut a = json!({ "action": "create", "drone_id": "d1", "cron": "* * * * *" });
            a.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            assert!(route(&a).unwrap_err().to_string().contains("drone_id doesn't take"), "{a}");
        }
        for neither_or_both in [json!({ "action": "create", "drone_id": "d1" }), json!({ "action": "create", "drone_id": "d1", "cron": "* * * * *", "event": {} })] {
            assert!(route(&neither_or_both).unwrap_err().to_string().contains("exactly one of cron"));
        }
    }

    #[test]
    fn a_parameter_of_the_other_kind_is_refused() {
        let e = route(&json!({ "action": "create", "every": "5m", "prompt": "p", "max_fires": 3 })).unwrap_err().to_string();
        assert_eq!(e, "Schedule create with every doesn't take max_fires: it belongs to a trigger on a cron schedule (cron)");
        let e = route(&json!({ "action": "create", "cron": "* * * * *", "prompt": "p", "to": "a", "immediate": true, "max_iterations": 2 }))
            .unwrap_err()
            .to_string();
        assert_eq!(e, "Schedule create with cron doesn't take max_iterations, immediate: they belong to a loop (every)");
    }

    #[test]
    fn create_is_a_cron_job_or_a_loop() {
        let (tool, args) = route(&json!({ "action": "create", "cron": "0 9 * * 1-5", "name": "n", "prompt": "p", "to": "a" })).unwrap();
        assert_eq!(tool, "CronCreate");
        assert_eq!(args["expression"], "0 9 * * 1-5");
        let (tool, args) = route(&json!({ "action": "create", "every": "5m", "prompt": "p" })).unwrap();
        assert_eq!(tool, "Loop");
        assert_eq!(args["interval"], "5m");
        assert!(route(&json!({ "action": "create", "prompt": "p" })).is_err());
        assert!(route(&json!({ "action": "create", "cron": "x", "every": "5m" })).is_err());
    }

    #[test]
    fn an_id_says_whether_it_is_a_loop_or_a_cron_job() {
        let (tool, args) = route(&json!({ "action": "delete", "id": "loop-3" })).unwrap();
        assert_eq!((tool, args["loop_id"].as_str()), ("LoopStop", Some("loop-3")));
        assert_eq!(route(&json!({ "action": "delete", "id": "c0ffee" })).unwrap().0, "CronDelete");
        assert_eq!(route(&json!({ "action": "pause", "id": "c0ffee" })).unwrap().0, "CronPause");
        assert!(route(&json!({ "action": "pause", "id": "loop-1" })).unwrap_err().to_string().contains("can't be paused"));
        assert!(route(&json!({ "action": "stop" })).unwrap_err().to_string().contains("unknown action"));
    }

    #[test]
    fn the_run_actions_go_to_the_cron_handlers_and_refuse_a_loop() {
        assert_eq!(route(&json!({ "action": "history", "id": "c0ffee" })).unwrap().0, "CronHistory");
        assert_eq!(route(&json!({ "action": "run_now", "id": "c0ffee" })).unwrap().0, "CronRunNow");
        let (tool, args) = route(&json!({ "action": "report", "run_id": "r1", "outcome": "ok" })).unwrap();
        assert_eq!((tool, args["run_id"].as_str()), ("CronReport", Some("r1")));
        for action in ["history", "run_now"] {
            let e = route(&json!({ "action": action, "id": "loop-2" })).unwrap_err().to_string();
            assert!(e.contains("only a trigger"), "{action}: {e}");
        }
        let e = route(&json!({ "action": "create", "every": "5m", "prompt": "p", "catch_up": "latest" })).unwrap_err().to_string();
        assert!(e.contains("catch_up"), "{e}");
    }

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::SCHEDULE_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }
}
