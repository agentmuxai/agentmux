// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sign-in check of a harness that has no status command but answers its protocol: GitHub Copilot CLI.
//!
//! Copilot 1.0.x has `copilot login` and nothing to ask whether it worked (`copilot auth status` is read as a prompt and
//! exits 1 whatever the state). Its `--acp` server says it: `session/new` answers "Authentication required" (-32000)
//! until a sign-in exists (the fixture `acp_fixtures/copilot-1.0.122-signed-out.jsonl`). The catalog gives such a
//! harness `["--acp"]` as its check command, and this runs it: start the server, initialize, ask for a session, read the
//! answer, and stop it.

use std::collections::HashMap;
use std::process::Stdio;

use agentmux_common::sign_in::SignIn;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// The check command a harness names to be asked this way.
const CHECK_ARG: &str = "--acp";

/// Shorter than the 10 s the panel's poll gives a check, so a slow start answers "unknown" instead of timing out there.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

/// Whether `auth_check_args` ask for this check.
pub(crate) fn is_acp_check(auth_check_args: &[String]) -> bool {
    matches!(auth_check_args, [only] if only == CHECK_ARG)
}

/// What the answer to `session/new` says about the sign-in: a session means signed in, and so does an error that is not about
/// the sign-in (Copilot says "Authentication required" before it asks the service anything, so an error from the service, such
/// as an account without Copilot access or a request that failed, came after it accepted the stored credential). Only the
/// harness's own sign-in refusal means signed out, and an answer with neither a session nor an error says nothing. Reading the
/// other errors as "not signed in" left a finished login for ever unconfirmed.
pub(super) fn verdict(answer: &Value) -> SignIn {
    let Some(error) = answer.get("error") else {
        return if answer.get("result").is_some() { SignIn::SignedIn } else { SignIn::Unknown };
    };
    if refuses_sign_in(error) {
        return SignIn::SignedOut;
    }
    let reason = error.get("message").and_then(Value::as_str).unwrap_or_default();
    tracing::info!(reason, "acp sign-in check: the harness has a sign-in but refused a session for another reason");
    SignIn::SignedIn
}

/// Whether an error from `session/new` is the harness saying there is no (valid) sign-in.
fn refuses_sign_in(error: &Value) -> bool {
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    let data = error.get("data");
    let category = data.and_then(|d| d.get("category")).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    error.get("code").and_then(Value::as_i64) == Some(-32000)
        || message.contains("authentication required")
        || category.contains("authentication")
        || data.and_then(|d| d.get("status")).and_then(Value::as_i64) == Some(401)
}

fn request(id: u64, method: &str, params: Value) -> String {
    format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
}

/// The next answer with `id`, skipping the notifications and requests the server sends on its own.
async fn answer_to<R: tokio::io::AsyncBufRead + Unpin>(lines: &mut tokio::io::Lines<R>, id: u64) -> Result<Value, String> {
    loop {
        let line = lines.next_line().await.map_err(|e| e.to_string())?.ok_or("the harness ended before it answered")?;
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if v.get("id").and_then(Value::as_u64) == Some(id) && v.get("method").is_none() {
                return Ok(v);
            }
        }
    }
}

/// Whether the `--acp` harness at `program` is signed in under `env`. A harness that could not be asked (it did not start, or
/// did not answer in time) is `Unknown`, never signed out.
pub(crate) async fn signed_in(program: &str, env: &HashMap<String, String>) -> SignIn {
    ask(program, env).await.unwrap_or_else(|why| {
        tracing::info!(why = %why, "acp sign-in check: no answer");
        SignIn::Unknown
    })
}

async fn ask(program: &str, env: &HashMap<String, String>) -> Result<SignIn, String> {
    let mut cmd = super::make_cli_cmd(program);
    crate::backend::pane_env::sanitize_external_command(&mut cmd);
    cmd.arg(CHECK_ARG);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("failed to run auth check: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("auth check has no stdin")?;
    let stdout = child.stdout.take().ok_or("auth check has no stdout")?;
    let ask = async {
        let mut lines = BufReader::new(stdout).lines();
        let initialize = json!({ "protocolVersion": 1, "clientCapabilities": {} });
        stdin.write_all(request(1, "initialize", initialize).as_bytes()).await.map_err(|e| e.to_string())?;
        answer_to(&mut lines, 1).await?;
        let session = json!({ "cwd": std::env::temp_dir().to_string_lossy(), "mcpServers": [] });
        stdin.write_all(request(2, "session/new", session).as_bytes()).await.map_err(|e| e.to_string())?;
        Ok(verdict(&answer_to(&mut lines, 2).await?))
    };
    // `child` is dropped on every way out, and kill_on_drop stops the server.
    tokio::time::timeout(CHECK_TIMEOUT, ask).await.map_err(|_| "auth check timed out".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNED_OUT: &str = include_str!("../../../../srv-core/src/backend/blockcontroller/acp_fixtures/copilot-1.0.122-signed-out.jsonl");

    fn fixture_answer(id: u64) -> Value {
        SIGNED_OUT.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["id"] == id).expect("fixture line")
    }

    #[test]
    fn the_check_is_asked_only_for_the_acp_argument() {
        assert!(is_acp_check(&["--acp".to_string()]));
        assert!(!is_acp_check(&[]));
        assert!(!is_acp_check(&["--list-models".to_string()]));
        assert!(!is_acp_check(&["--acp".to_string(), "x".to_string()]));
    }

    #[test]
    fn the_recorded_signed_out_answer_is_signed_out() {
        assert_eq!(verdict(&fixture_answer(2)), SignIn::SignedOut);
    }

    #[test]
    fn a_session_is_signed_in() {
        assert_eq!(verdict(&json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s1" } })), SignIn::SignedIn);
    }

    /// What Copilot 1.0.125 answers once a sign-in is stored and the service does not give a session (here a 404 from it).
    #[test]
    fn an_error_from_the_service_after_a_sign_in_is_still_a_sign_in() {
        let refused = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "404 Not Found", "data": { "category": "connection", "message": "404 Not Found", "status": 404 } } });
        assert_eq!(verdict(&refused), SignIn::SignedIn);
        let no_access = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "Internal error" } });
        assert_eq!(verdict(&no_access), SignIn::SignedIn);
    }

    /// An account the service refuses (403, "not authorized to use this Copilot feature") is signed in: the sign-in worked.
    #[test]
    fn an_account_the_service_refuses_is_still_a_sign_in() {
        let message = "403 \"unauthorized: not authorized to use this Copilot feature\\n\"";
        for data in [json!(null), json!({ "category": "authorization", "status": 403 }), json!({ "category": "connection", "status": 403 })] {
            let refused = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": message, "data": data } });
            assert_eq!(verdict(&refused), SignIn::SignedIn, "{refused}");
        }
    }

    #[test]
    fn a_refused_credential_is_signed_out() {
        let unauthorized = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "401 Unauthorized", "data": { "category": "connection", "status": 401 } } });
        assert_eq!(verdict(&unauthorized), SignIn::SignedOut);
        let by_category = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "Bad credentials", "data": { "category": "authentication" } } });
        assert_eq!(verdict(&by_category), SignIn::SignedOut);
        let by_words = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32603, "message": "Authentication required" } });
        assert_eq!(verdict(&by_words), SignIn::SignedOut);
    }

    #[test]
    fn an_answer_with_neither_a_session_nor_an_error_says_nothing() {
        assert_eq!(verdict(&json!({ "jsonrpc": "2.0", "id": 2 })), SignIn::Unknown);
    }

    #[tokio::test]
    async fn a_harness_that_cannot_be_started_is_an_error_not_a_sign_in() {
        // A harness that cannot be asked is not signed out.
        assert_eq!(signed_in("agentmux-no-such-harness-binary", &HashMap::new()).await, SignIn::Unknown);
    }

    #[test]
    fn the_recorded_initialize_answer_is_what_the_check_skips_past() {
        // The server's first answer carries `result`, not an error: it is read for its id only.
        assert!(fixture_answer(1).get("result").is_some());
    }
}
