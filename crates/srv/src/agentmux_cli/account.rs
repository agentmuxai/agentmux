// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux account` (task #2811): whether an AgentMux account is connected to this server, signing in through the browser, and
//! signing out. The server does it (`agentmux-srv account`, which asks the running server and proves its key): this program
//! only hands the request on. Whether the run is the person's own is decided by the server, not here.

use crate::client::{cmd_client, run_client};
use crate::DataPaths;

#[derive(clap::Args, Debug)]
pub struct AccountArgs {
    /// `status` (the default) says whether an account is connected; `sign-in` connects one through your browser; `sign-out`
    /// disconnects it.
    #[arg(value_parser = ["status", "sign-in", "sign-out"], default_value = "status")]
    pub action: String,
    /// `status`: print the answer as one line of JSON.
    #[arg(long)]
    pub json: bool,
    /// `sign-in`: go straight to this provider (`Google` or `SignInWithApple`) instead of the email sign-in.
    #[arg(long, value_name = "NAME")]
    pub provider: Option<String>,
    /// `sign-in`: only print the sign-in page's address; do not open a browser here.
    #[arg(long)]
    pub print: bool,
    /// `sign-out`: do not ask first.
    #[arg(long)]
    pub yes: bool,
}

impl AccountArgs {
    /// What `agentmux-srv account` is given.
    fn to_args(&self) -> Vec<String> {
        let mut args = vec![self.action.clone()];
        args.extend([(self.json, "--json"), (self.print, "--print"), (self.yes, "--yes")].iter().filter(|(on, _)| *on).map(|(_, flag)| flag.to_string()));
        if let Some(provider) = &self.provider {
            args.extend(["--provider".to_string(), provider.clone()]);
        }
        args
    }
}

pub(super) fn cmd_account(paths: &DataPaths, args: &AccountArgs) -> i32 {
    cmd_client(paths, "account", &args.to_args())
}

/// The server's answer about the account, as `agentmux-srv account status --json` prints it; None when the server does not say
/// (it is an older version, or does not answer).
pub(super) fn asked(paths: &DataPaths) -> Option<serde_json::Value> {
    let (code, out) = run_client(paths, "account", &["status".to_string(), "--json".to_string()], true);
    if code != 0 {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(out.lines().next()?).ok().filter(|v| v["result"] == "status")
}

/// What `status` says of the account, one line.
pub(super) fn line(answer: &serde_json::Value) -> String {
    let who = answer["email"].as_str().map_or_else(|| "an AgentMux account".to_string(), |e| format!("the AgentMux account {e}"));
    if answer["offered"] == false {
        "not offered on this server".to_string()
    } else if answer["connected"] == true && answer["needs_reauth"] == true {
        format!("{who} needs signing in again (`agentmux account sign-in`)")
    } else if answer["connected"] == true {
        format!("connected: {who}")
    } else if answer["login_state"] == "other_gateway" {
        answer["login_error"].as_str().unwrap_or("signed out: this channel's cloud state belongs to another gateway").to_string()
    } else if answer["login_state"] == "waiting" {
        "not connected (a sign-in is waiting for the browser)".to_string()
    } else {
        "not connected (`agentmux account sign-in` connects one)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(action: &str) -> AccountArgs {
        AccountArgs { action: action.into(), json: false, provider: None, print: false, yes: false }
    }

    #[test]
    fn the_flags_go_on_to_the_server_as_they_were_given() {
        assert_eq!(args("status").to_args(), ["status"]);
        let signing_in = AccountArgs { provider: Some("Google".into()), print: true, ..args("sign-in") };
        assert_eq!(signing_in.to_args(), ["sign-in", "--print", "--provider", "Google"]);
        assert_eq!(AccountArgs { yes: true, ..args("sign-out") }.to_args(), ["sign-out", "--yes"]);
        assert_eq!(AccountArgs { json: true, ..args("status") }.to_args(), ["status", "--json"]);
    }

    #[test]
    fn the_status_line_says_plainly_how_the_account_stands() {
        let said = |v: serde_json::Value| line(&v);
        assert_eq!(said(serde_json::json!({ "offered": true, "connected": true, "email": "pat@example.test" })), "connected: the AgentMux account pat@example.test");
        assert_eq!(said(serde_json::json!({ "offered": true, "connected": true })), "connected: an AgentMux account");
        assert!(said(serde_json::json!({ "offered": true, "connected": true, "needs_reauth": true })).contains("needs signing in again"));
        assert!(said(serde_json::json!({ "offered": true, "connected": false, "login_state": "waiting" })).contains("waiting for the browser"));
        assert!(said(serde_json::json!({ "offered": true, "connected": false, "login_state": "idle" })).contains("not connected"));
        assert_eq!(said(serde_json::json!({ "offered": false, "connected": false })), "not offered on this server");
        assert_eq!(said(serde_json::json!({ "offered": true, "connected": false, "login_state": "other_gateway", "login_error": "belongs to production" })), "belongs to production");
    }
}
