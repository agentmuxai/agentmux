// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A model for a Hermes agent that is signed in to the Nous Portal and has none (task #50101).
//!
//! `hermes auth add nous` (what "Log in" runs) saves the sign-in and makes the Portal the provider, but picks no model, as
//! `hermes setup --portal` did in its terminal. Hermes's own chat falls back to a default for a provider with no model; its ACP
//! server (`hermes acp`, the one AgentMux runs) does not, and sends an empty one, so the first turn of a freshly signed-in agent
//! fails. At launch, an agent that is signed in to the Portal, names no endpoint of its own and has no model in its `config.yaml`
//! is given the one Hermes itself uses for the provider when none was picked (`get_default_model_for_provider`, a cost-safe model,
//! not the dearest of the Portal's list), written with Hermes's own `hermes config set`. A model the person picked is never
//! replaced: nothing runs when one is set. Any step that fails leaves the agent as it was, and the launch goes on.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// How long each of Hermes's own commands may run (it starts Python and reads its model catalog).
const WAIT: Duration = Duration::from_secs(20);
/// What Hermes uses for a provider that has no model, read through the install's own Python.
const SNIPPET: &str = "from hermes_cli.models import get_default_model_for_provider as g; print(g('nous'))";

/// Run on the spawn env of a Hermes agent (`cli` is the `hermes` program, `env` has the agent's own `HERMES_HOME`) before it starts.
pub(super) fn at_launch(cli: &str, env: &HashMap<String, String>) {
    match seed(cli, env) {
        Ok(Some(model)) => tracing::info!(model = %model, "hermes: a signed-in agent with no model was given Hermes's default for the Nous Portal"),
        Ok(None) => {}
        Err(why) => tracing::warn!(error = %why, "hermes: no default model was set for a signed-in agent; its first turn may fail until one is picked"),
    }
}

fn seed(cli: &str, env: &HashMap<String, String>) -> Result<Option<String>, String> {
    let named = |key: &str| env.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    // An agent on an endpoint of its own names its model there (`hermes_model_block`).
    let Some(home) = named("HERMES_HOME").filter(|_| named("OPENAI_BASE_URL").is_none()).map(PathBuf::from) else {
        return Ok(None);
    };
    let signed_in = std::fs::read_to_string(account_root(&home).join("auth.json")).is_ok_and(|text| signed_in_to_portal(&text));
    if !signed_in {
        return Ok(None);
    }
    if std::fs::read_to_string(home.join("config.yaml")).is_ok_and(|text| model_is_set(&text)) {
        return Ok(None);
    }
    let python = python_beside(&install_program(cli)).ok_or("no Python beside the hermes program")?;
    // The file said none; Hermes has the last word, since it reads other shapes of the file.
    let (ok, shown) = run(cli, &["config", "get", "model.default"], &home)?;
    if ok && is_a_model(&shown) {
        return Ok(None);
    }
    let (ok, out) = run(&python.to_string_lossy(), &["-I", "-c", SNIPPET], &home)?;
    let model = model_id(&out).filter(|_| ok).ok_or("Hermes named no default model for the Portal")?;
    for (key, value) in [("model.default", model.as_str()), ("model.provider", "nous")] {
        if !run(cli, &["config", "set", key, value], &home)?.0 {
            return Err(format!("`hermes config set {key}` failed"));
        }
    }
    Ok(Some(model))
}

/// The folder that holds the account's sign-in: the agent's `profiles/<uid>` home reads the `auth.json` of the folder above `profiles`
/// (`hermes_home`); any other home holds its own.
fn account_root(home: &Path) -> PathBuf {
    match home.parent() {
        Some(profiles) if profiles.file_name().is_some_and(|n| n == "profiles") => profiles.parent().unwrap_or(profiles).to_path_buf(),
        _ => home.to_path_buf(),
    }
}

/// Whether an `auth.json` holds a Nous Portal sign-in.
fn signed_in_to_portal(auth_json: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(auth_json) else { return false };
    let Some(nous) = json.pointer("/providers/nous") else { return false };
    ["access_token", "refresh_token", "agent_key"].iter().any(|k| nous.get(k).and_then(|v| v.as_str()).is_some_and(|v| !v.trim().is_empty()))
}

/// Whether a `config.yaml` names a model: `model: <name>`, or a `default:` (or `model:`) under a top-level `model:` block. Text only,
/// as `hermes_model_block` reads the file; a shape it cannot read as set is left to `hermes config get`.
fn model_is_set(config: &str) -> bool {
    let mut in_model = false;
    for line in config.lines() {
        let content = line.trim_start();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        if content.len() == line.len() {
            in_model = false;
            if let Some(rest) = value_of(content, "model") {
                if has_value(rest) {
                    return true;
                }
                in_model = true;
            }
        } else if in_model && ["default", "model"].iter().any(|key| value_of(content, key).is_some_and(has_value)) {
            return true;
        }
    }
    false
}

/// What follows `key:` on a line that starts with it.
fn value_of<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.strip_prefix(key)?.strip_prefix(':')
}

/// Whether the text after a key's colon is a value (not empty, a comment, or a null).
fn has_value(rest: &str) -> bool {
    let value = rest.split(" #").next().unwrap_or("").trim();
    !matches!(value, "" | "\"\"" | "''" | "{}" | "~" | "null") && !value.starts_with('#')
}

/// Whether what `hermes config get model.default` printed is a model: it exits 0 for a key that is there with no value too (empty,
/// `None`, `null`).
fn is_a_model(shown: &str) -> bool {
    !matches!(shown.trim(), "" | "None" | "null" | "~" | "\"\"" | "''")
}

/// The model Hermes printed, when it is one: a single plain id (letters, digits and `. _ : / @ + -`).
fn model_id(output: &str) -> Option<String> {
    let id = output.trim();
    let plain = !id.is_empty() && id.len() <= 200 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '@' | '+' | '-'));
    plain.then(|| id.to_string())
}

/// The program `cli` names, found where it really is: a bare name on the PATH, and a link (the one Hermes's installer leaves in
/// `~/.local/bin`) followed into the install that holds its Python.
fn install_program(cli: &str) -> PathBuf {
    let given = Path::new(cli);
    let found = if given.parent().is_some_and(|d| !d.as_os_str().is_empty()) {
        given.to_path_buf()
    } else {
        let on_path = std::env::var("PATH").ok().and_then(|path| agentmux_common::find_on_path(cli, &path).into_iter().next());
        on_path.unwrap_or_else(|| given.to_path_buf())
    };
    if found.is_symlink() { std::fs::canonicalize(&found).unwrap_or(found) } else { found }
}

/// The Python of the install `cli` belongs to: the one beside it (a virtual environment's `Scripts` or `bin`).
fn python_beside(cli: &Path) -> Option<PathBuf> {
    let dir = cli.parent().filter(|d| !d.as_os_str().is_empty())?;
    ["python.exe", "python3", "python"].iter().map(|name| dir.join(name)).find(|p| p.is_file())
}

/// `program args` with `HERMES_HOME` as `home`, killed after [`WAIT`]: whether it exited with success, and what it printed.
fn run(program: &str, args: &[&str], home: &Path) -> Result<(bool, String), String> {
    let mut cmd = agentmux_common::make_cli_std_cmd(program);
    // A third-party program: none of this instance's identity goes with it.
    crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
    cmd.args(args).env("HERMES_HOME", home).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("could not start {program}: {e}"))?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.take(64 * 1024).read_to_string(&mut out);
        }
        out
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > WAIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} did not finish in {} s", WAIT.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("could not wait for {program}: {e}")),
        }
    };
    Ok((status.success(), reader.join().unwrap_or_default()))
}

#[cfg(test)]
#[path = "hermes_default_model_tests.rs"]
mod tests;
