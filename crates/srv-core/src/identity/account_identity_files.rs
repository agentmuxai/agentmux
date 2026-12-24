// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who a Muse, Copilot, Grok or Codex sign-in is, read from the files the harness itself keeps in the account's folder.
//!
//! Claude records its login in `.claude.json` (`account_email.rs`); these three keep it elsewhere, and AgentMux
//! never read it, so their accounts stayed named `<provider>-oauth` and the composer had nothing to show. Each
//! reader takes only the identity fields (an address, else a name): the tokens sitting next to them in the same
//! file are not copied, kept or logged.

use serde_json::Value;
use std::path::Path;

/// The address, else the user name, the provider's own files in `dir` say the sign-in is for. `None` when the
/// provider is not one of these three, or its files name nobody.
pub fn identity_from_dir(provider: &str, dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    let dir = Path::new(dir);
    match provider {
        "muse" => muse_identity(&std::fs::read_to_string(dir.join("muse").join("auth.json")).ok()?),
        "grok" => grok_identity(&std::fs::read_to_string(dir.join("auth.json")).ok()?),
        "copilot" => copilot_identity(&std::fs::read_to_string(dir.join("config.json")).ok()?),
        "codex" => codex_identity(&std::fs::read_to_string(dir.join("auth.json")).ok()?),
        _ => None,
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// `providers.meta.user_email` of Muse's `muse/auth.json`, else `user_full_name`.
fn muse_identity(raw: &str) -> Option<String> {
    let json: Value = serde_json::from_str(raw).ok()?;
    let meta = json.get("providers")?.get("meta")?;
    text(meta, "user_email").or_else(|| text(meta, "user_full_name")).map(str::to_string)
}

/// Grok's `auth.json` is an object of sign-ins keyed `<issuer>::<id>`, each with `email` and `first_name`. With more
/// than one, the newest (`create_time`, an RFC 3339 text that sorts as written) is the one in use.
fn grok_identity(raw: &str) -> Option<String> {
    let json: Value = serde_json::from_str(raw).ok()?;
    let newest = json
        .as_object()?
        .values()
        .filter(|v| text(v, "email").is_some() || text(v, "first_name").is_some())
        .max_by_key(|v| text(v, "create_time").unwrap_or("").to_string())?;
    text(newest, "email").or_else(|| text(newest, "first_name")).map(str::to_string)
}

/// Codex's `auth.json` keeps the ChatGPT sign-in's `id_token`, a JWT whose payload carries the account's `email`.
/// Only that one claim is read, from the payload alone: the token itself is neither verified, copied nor logged.
fn codex_identity(raw: &str) -> Option<String> {
    let claims = codex_claims(&serde_json::from_str(raw).ok()?)?;
    text(&claims, "email").map(str::to_string)
}

/// The claims of the `id_token` in a parsed Codex `auth.json`.
fn codex_claims(auth: &Value) -> Option<Value> {
    use base64::Engine;
    let token = text(auth.get("tokens")?, "id_token")?;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The ChatGPT account (workspace) a Codex sign-in in `dir` is for: `tokens.account_id` of its `auth.json`, else the
/// `chatgpt_account_id` claim of its `id_token`. One email can have several, with separate quotas. An id, not a secret.
pub fn codex_account_id(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    let raw = std::fs::read_to_string(Path::new(dir).join("auth.json")).ok()?;
    codex_account_id_of(&serde_json::from_str(&raw).ok()?)
}

/// The workspace alone, kept beside `auth.json` for while that file is sealed away between runs (`signin_seal`) or signed
/// out. An id, not a secret.
const WORKSPACE_FILE: &str = "auth.json.workspace";

/// [`codex_account_id`], or while there is no `auth.json` the workspace it last named.
pub fn codex_workspace(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    if Path::new(dir).join("auth.json").exists() {
        return codex_account_id(dir);
    }
    let kept = std::fs::read_to_string(Path::new(dir).join(WORKSPACE_FILE)).ok()?;
    Some(kept.trim()).filter(|w| !w.is_empty()).map(str::to_string)
}

/// Keep beside `auth.json` the workspace the sign-in text `auth` names, or none when it names none.
pub(crate) fn keep_codex_workspace(dir: &Path, auth: &str) {
    let file = dir.join(WORKSPACE_FILE);
    let _ = match serde_json::from_str::<Value>(auth).ok().and_then(|a| codex_account_id_of(&a)) {
        Some(workspace) => std::fs::write(&file, workspace),
        None => std::fs::remove_file(&file),
    };
}

fn codex_account_id_of(auth: &Value) -> Option<String> {
    if let Some(id) = auth.get("tokens").and_then(|t| text(t, "account_id")) {
        return Some(id.to_string());
    }
    let claims = codex_claims(auth)?;
    text(claims.get("https://api.openai.com/auth")?, "chatgpt_account_id").map(str::to_string)
}

/// Copilot has no address: its `config.json` (JSON under `//` comment lines) names the GitHub user, the last one
/// signed in first.
fn copilot_identity(raw: &str) -> Option<String> {
    let body: String = raw.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let json: Value = serde_json::from_str(&body).ok()?;
    json.get("lastLoggedInUser")
        .and_then(|u| text(u, "login"))
        .or_else(|| json.get("loggedInUsers")?.as_array()?.iter().find_map(|u| text(u, "login")))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(payload: &str) -> String {
        use base64::Engine;
        let enc = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        format!("{}.{}.sig", enc(r#"{"alg":"none"}"#), enc(payload))
    }

    #[test]
    fn codex_gives_the_address_in_the_id_token() {
        let auth = |t: &str| format!(r#"{{"tokens":{{"id_token":"{t}","access_token":"SECRET"}}}}"#);
        let ok = auth(&jwt(r#"{"email":" me@example.com ","sub":"x"}"#));
        assert_eq!(codex_identity(&ok).as_deref(), Some("me@example.com"));
        assert_eq!(codex_identity(&auth(&jwt(r#"{"sub":"x"}"#))), None, "no email claim");
        assert_eq!(codex_identity(&auth("not-a-jwt")), None);
        assert_eq!(codex_identity(&auth("a.%%%.c")), None, "payload that is not base64");
        assert_eq!(codex_identity(r#"{"OPENAI_API_KEY":"sk-x"}"#), None, "an API-key login has no tokens");
        assert_eq!(codex_identity("not json"), None);
    }

    #[test]
    fn codex_gives_the_workspace_from_the_file_else_the_token_claim() {
        let parse = |s: &str| codex_account_id_of(&serde_json::from_str(s).unwrap());
        assert_eq!(parse(r#"{"tokens":{"account_id":" ws-1 ","id_token":"x"}}"#).as_deref(), Some("ws-1"));
        let claim = jwt(r#"{"email":"me@example.com","https://api.openai.com/auth":{"chatgpt_account_id":"ws-2"}}"#);
        assert_eq!(parse(&format!(r#"{{"tokens":{{"id_token":"{claim}"}}}}"#)).as_deref(), Some("ws-2"));
        assert_eq!(parse(r#"{"OPENAI_API_KEY":"sk-x"}"#), None, "an API-key login has no workspace");
        assert_eq!(parse(r#"{"tokens":{"id_token":"a.b.c"}}"#), None);
    }

    #[test]
    fn muse_gives_the_address_else_the_full_name() {
        let both = r#"{"providers":{"meta":{"access_token":"SECRET","user_email":" me@example.com ","user_full_name":"Me Q"}}}"#;
        assert_eq!(muse_identity(both).as_deref(), Some("me@example.com"));
        let name_only = r#"{"providers":{"meta":{"user_email":"","user_full_name":"Me Q"}}}"#;
        assert_eq!(muse_identity(name_only).as_deref(), Some("Me Q"));
        assert_eq!(muse_identity(r#"{"providers":{"meta":{"access_token":"x"}}}"#), None);
        assert_eq!(muse_identity("not json"), None);
    }

    #[test]
    fn grok_takes_the_newest_sign_in_and_falls_back_to_the_first_name() {
        let two = r#"{
            "https://auth.x.ai::old": {"email":"old@example.com","create_time":"2026-01-01T00:00:00Z","key":"SECRET"},
            "https://auth.x.ai::new": {"email":"new@example.com","create_time":"2026-06-01T00:00:00Z","refresh_token":"SECRET"}
        }"#;
        assert_eq!(grok_identity(two).as_deref(), Some("new@example.com"));
        let name = r#"{"https://auth.x.ai::a": {"email":"","first_name":"Sam","create_time":"2026-01-01T00:00:00Z"}}"#;
        assert_eq!(grok_identity(name).as_deref(), Some("Sam"));
        assert_eq!(grok_identity(r#"{"https://auth.x.ai::a": {"key":"SECRET"}}"#), None);
        assert_eq!(grok_identity("[]"), None);
    }

    #[test]
    fn copilot_names_the_github_user_through_the_comment_lines() {
        let cfg = "// User settings belong in settings.json.\n// This file is managed automatically.\n{\n  \"loggedInUsers\": [{\"host\":\"https://github.com\",\"login\":\"first\"}],\n  \"lastLoggedInUser\": {\"host\":\"https://github.com\",\"login\":\"last\"}\n}";
        assert_eq!(copilot_identity(cfg).as_deref(), Some("last"));
        let only_list = "// c\n{\"loggedInUsers\":[{\"login\":\"first\"}]}";
        assert_eq!(copilot_identity(only_list).as_deref(), Some("first"));
        assert_eq!(copilot_identity("// c\n{}"), None);
    }

    #[test]
    fn reads_each_providers_file_in_the_account_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap();
        std::fs::create_dir(dir.path().join("muse")).unwrap();
        std::fs::write(dir.path().join("muse").join("auth.json"), r#"{"providers":{"meta":{"user_email":"m@example.com"}}}"#).unwrap();
        std::fs::write(dir.path().join("auth.json"), r#"{"i::1":{"email":"g@example.com"}}"#).unwrap();
        std::fs::write(dir.path().join("config.json"), "{\"lastLoggedInUser\":{\"login\":\"octo\"}}").unwrap();
        assert_eq!(identity_from_dir("muse", d).as_deref(), Some("m@example.com"));
        assert_eq!(identity_from_dir("grok", d).as_deref(), Some("g@example.com"));
        assert_eq!(identity_from_dir("copilot", d).as_deref(), Some("octo"));
        assert_eq!(identity_from_dir("codex", d), None);
        assert_eq!(identity_from_dir("muse", "/no/such/dir"), None);
        assert_eq!(identity_from_dir("muse", ""), None);
    }
}
