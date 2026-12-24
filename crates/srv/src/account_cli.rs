// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux account` against a running Headless server (task #2811): say whether an AgentMux account is connected, sign in
//! through the browser, and sign out.
//!
//! Signing in prints the sign-in page's address (and tries to open it), asks for the code that page shows once the person has
//! signed in (their browser may be on any computer), and waits while the server finishes. It proves the server's key the way
//! `open` does before anything is sent. Whether the run is the person's own is not decided here: the server finds this process and decides, and an agent's
//! run changes nothing.
//!
//! Exit codes: 0 done (or nothing to do), 1 not done (declined, failed, cancelled, not the person's run), 2 bad use,
//! 3 could not do it (no terminal to ask on, server not reachable, the wait ran out).

use std::time::Duration;

use crate::open_cli::Terminal;
use crate::server::local_session_account::AccountAnswer;
use crate::update_cli::{Pace, Tick, ASK_LIMIT};

/// How many looks (a second apart) a sign-in is followed: the server's own limit on one, and a little more.
const FOLLOW_TICKS: u64 = 5 * 60 + 15;

/// How long the person has to paste the code: the server's own limit on a sign-in.
const PASTE_LIMIT: Duration = Duration::from_secs(5 * 60);

/// How many times a code that isn't taken may be pasted again.
const PASTE_TRIES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// `json`: the server's answer as one line of JSON, for `agentmux status` and scripts.
    Status { json: bool },
    /// `provider`: `Google` or `SignInWithApple` to go straight to it. `print`: only print the address, do not open it.
    SignIn { provider: Option<String>, print: bool },
    SignOut { yes: bool },
}

/// The server, as `account` talks to it (a trait so the flow is tested without a network).
pub(crate) trait AccountServer {
    /// `action` is one of `status`, `begin`, `code`, `cancel` or `disconnect`; `value` is the provider for `begin` and the
    /// pasted code for `code`.
    async fn ask(&self, action: &str, value: Option<&str>) -> Result<AccountAnswer, String>;
}

/// How the account stands, as the server said.
struct Standing {
    offered: bool,
    connected: bool,
    email: Option<String>,
    needs_reauth: bool,
    login_state: String,
    login_error: Option<String>,
}

async fn standing<S: AccountServer>(server: &S) -> Result<Standing, String> {
    match server.ask("status", None).await? {
        AccountAnswer::Status { offered, connected, email, needs_reauth, login_state, login_error } => {
            Ok(Standing { offered, connected, email, needs_reauth, login_state, login_error })
        }
        AccountAnswer::Unavailable { message } => Err(message),
        _ => Err("the server answered something this command does not know (is it an older version?)".to_string()),
    }
}

fn who(email: &Option<String>) -> String {
    email.as_deref().map_or_else(|| "an AgentMux account".to_string(), |e| format!("the AgentMux account {e}"))
}

/// What `status` says of the account, a line.
pub(crate) fn line(s: &AccountAnswer) -> String {
    match s {
        AccountAnswer::Status { offered: false, .. } => "not offered on this server".to_string(),
        AccountAnswer::Status { connected: true, needs_reauth: true, email, .. } => format!("{} needs signing in again (`agentmux account sign-in`)", who(email)),
        AccountAnswer::Status { connected: true, email, .. } => format!("connected: {}", who(email)),
        AccountAnswer::Status { login_state, login_error, .. } if login_state == "other_gateway" => {
            login_error.clone().unwrap_or_else(|| "signed out: this channel's cloud state belongs to another gateway".to_string())
        }
        AccountAnswer::Status { login_state, .. } if login_state == "waiting" => "not connected (a sign-in is waiting for the browser)".to_string(),
        AccountAnswer::Status { .. } => "not connected (`agentmux account sign-in` connects one)".to_string(),
        _ => "unknown".to_string(),
    }
}

pub(crate) async fn run<S: AccountServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, action: &Action) -> i32 {
    let code = match action {
        Action::Status { json } => status(server, terminal, *json).await,
        Action::SignIn { provider, print } => sign_in(server, terminal, pace, provider.as_deref(), *print).await,
        Action::SignOut { yes } => sign_out(server, terminal, *yes).await,
    };
    match code {
        Ok(code) => code,
        Err(e) => {
            terminal.say(&format!("agentmux account: {e}"));
            3
        }
    }
}

async fn status<S: AccountServer, T: Terminal>(server: &S, terminal: &mut T, json: bool) -> Result<i32, String> {
    let answer = server.ask("status", None).await?;
    if let AccountAnswer::Unavailable { message } = &answer {
        return Err(message.clone());
    }
    if json {
        terminal.say(&serde_json::to_string(&answer).map_err(|e| e.to_string())?);
    } else {
        terminal.say(&format!("AgentMux account: {}", line(&answer)));
    }
    Ok(0)
}

async fn sign_in<S: AccountServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P, provider: Option<&str>, print: bool) -> Result<i32, String> {
    let before = standing(server).await?;
    if !before.offered {
        terminal.say("Signing in to an AgentMux account is not offered on this server.");
        return Ok(1);
    }
    if before.connected && !before.needs_reauth {
        terminal.say(&format!("Already connected: {}. `agentmux account sign-out` first to use another account.", who(&before.email)));
        return Ok(0);
    }
    let begun = server.ask("begin", provider).await;
    if begun.is_err() {
        // The request may have started a sign-in the server keeps waiting on, with no one holding its address.
        let _ = server.ask("cancel", None).await;
    }
    let url = match begun? {
        AccountAnswer::Begun { url } => url,
        AccountAnswer::Unavailable { message } | AccountAnswer::NotPerson { message } => {
            terminal.say(&format!("agentmux account: {message}"));
            return Ok(1);
        }
        _ => return Err("the server answered something this command does not know (is it an older version?)".to_string()),
    };
    let opened = !print && terminal.open_browser(&url).await;
    terminal.say(if opened { "Opened the sign-in page in your browser. If it did not open, or this is not the computer you sit at, open this address in any browser:" } else { "Open this address in a browser (any computer) and sign in:" });
    terminal.say(&format!("  {url}"));
    terminal.say("After you sign in, that page shows a code. Paste it here (Ctrl-C cancels). Never send it to anyone else.");
    if let Some(exit) = paste(server, terminal).await? {
        return Ok(exit);
    }
    follow(server, terminal, pace).await
}

/// Ask for the code the sign-in page shows and give it to the server. `None` once it is taken; else how the command ends.
async fn paste<S: AccountServer, T: Terminal>(server: &S, terminal: &mut T) -> Result<Option<i32>, String> {
    for _ in 0..PASTE_TRIES {
        let Some(code) = terminal.ask("Code: ", PASTE_LIMIT).await.filter(|c| !c.trim().is_empty()) else {
            break;
        };
        match server.ask("code", Some(code.trim())).await? {
            AccountAnswer::CodeTaken => return Ok(None),
            AccountAnswer::Unavailable { message } => terminal.say(&format!("agentmux account: {message}")),
            AccountAnswer::NotPerson { message } => {
                terminal.say(&format!("agentmux account: {message}"));
                return Ok(Some(1));
            }
            _ => return Err("the server answered something this command does not know (is it an older version?)".to_string()),
        }
    }
    let _ = server.ask("cancel", None).await;
    terminal.say("No code was taken. No account was connected. Run `agentmux account sign-in` to try again.");
    Ok(Some(1))
}

/// Watch the server until the sign-in ends, and say how.
async fn follow<S: AccountServer, T: Terminal, P: Pace>(server: &S, terminal: &mut T, pace: &mut P) -> Result<i32, String> {
    for _ in 0..FOLLOW_TICKS {
        if pace.tick().await == Tick::Interrupt {
            let _ = server.ask("cancel", None).await;
            terminal.say("Cancelled. No account was connected.");
            return Ok(1);
        }
        // The server restarting or the connection blinking is not the end of the sign-in: look again.
        let Ok(now) = standing(server).await else { continue };
        match now.login_state.as_str() {
            "failed" => {
                terminal.say(&format!("The sign-in did not complete: {}", now.login_error.unwrap_or_else(|| "no reason was given".to_string())));
                return Ok(1);
            }
            "idle" if now.connected && !now.needs_reauth => {
                terminal.say(&format!("Connected: {}.", who(&now.email)));
                return Ok(0);
            }
            // A cancel from the page or another terminal leaves the credentials that needed signing in again as they were.
            "idle" if now.connected => {
                terminal.say("The sign-in was cancelled. The account still needs signing in again.");
                return Ok(1);
            }
            "idle" => {
                terminal.say("The sign-in was cancelled. No account was connected.");
                return Ok(1);
            }
            _ => {}
        }
    }
    let _ = server.ask("cancel", None).await;
    terminal.say("The sign-in did not finish in time, and was cancelled. Run `agentmux account sign-in` to try again.");
    Ok(3)
}

async fn sign_out<S: AccountServer, T: Terminal>(server: &S, terminal: &mut T, yes: bool) -> Result<i32, String> {
    let before = standing(server).await?;
    if !before.connected {
        // A sign-in that holds only a refresh token reads as not connected and can still reconnect the server: the server's
        // sign-out is idempotent, so it is asked anyway.
        let (page, not_revoked) = match server.ask("disconnect", None).await {
            Ok(AccountAnswer::Unavailable { message }) => {
                terminal.say(&format!("agentmux account: {message}"));
                return Ok(1);
            }
            // A channel signed out because its cloud state belongs to another gateway: this is how it starts fresh on the one in use.
            Ok(AccountAnswer::SignedOut { sign_out_url, not_revoked }) if before.login_state == "other_gateway" => {
                terminal.say("Cleared. This channel now belongs to the gateway cloud:gateway names; sign in to connect it.");
                after_sign_out(terminal, sign_out_url, not_revoked).await;
                return Ok(0);
            }
            // A sign-in that held only a refresh token was still there to end.
            Ok(AccountAnswer::SignedOut { sign_out_url, not_revoked }) => (sign_out_url, not_revoked),
            _ => (None, None),
        };
        terminal.say("No AgentMux account is connected.");
        after_sign_out(terminal, page, not_revoked).await;
        return Ok(0);
    }
    if !yes {
        if !terminal.is_terminal() {
            terminal.say("agentmux account: there is no terminal to ask on. Add --yes to sign out without asking.");
            return Ok(3);
        }
        let prompt = format!("Sign this server out of {}? It leaves AgentMux Cloud until signed in again. [y/N] ", who(&before.email));
        if !terminal.ask(&prompt, ASK_LIMIT).await.as_deref().is_some_and(crate::open_cli::is_yes) {
            terminal.say("Nothing was changed.");
            return Ok(1);
        }
    }
    match server.ask("disconnect", None).await? {
        AccountAnswer::SignedOut { sign_out_url, not_revoked } => {
            terminal.say("Signed out of the AgentMux account.");
            after_sign_out(terminal, sign_out_url, not_revoked).await;
            Ok(0)
        }
        AccountAnswer::Unavailable { message } | AccountAnswer::NotPerson { message } => {
            terminal.say(&format!("agentmux account: {message}"));
            Ok(1)
        }
        _ => Err("the server answered something this command does not know (is it an older version?)".to_string()),
    }
}

/// What a sign-out leaves to the person: a revoke that failed, said, and the browser's own session, ended on the sign-out
/// page. The page is opened only where there is a person at a terminal.
async fn after_sign_out<T: Terminal>(terminal: &mut T, page: Option<String>, not_revoked: Option<String>) {
    if let Some(why) = not_revoked {
        terminal.say(&format!("agentmux account: this server is signed out, but the sign-in was not revoked: {why}"));
    }
    let Some(url) = page else { return };
    let opened = terminal.is_terminal() && terminal.open_browser(&url).await;
    terminal.say(if opened { "Opened the sign-out page, to sign your browser out too. If it did not open, or you signed in on another computer, open this address there:" } else { "To sign your browser out too, open this address in the browser you signed in with:" });
    terminal.say(&format!("  {url}"));
}

// ---- The real server ----

impl AccountServer for crate::update_cli::Remote {
    async fn ask(&self, action: &str, value: Option<&str>) -> Result<AccountAnswer, String> {
        // Starting a sign-in can take the server up to 30 s to get the address (the cloud's settings, the relay), then a little more.
        // Signing out revokes the sign-in at the sign-in service (two, on a channel that belonged to another gateway).
        let patience = Duration::from_secs(if matches!(action, "begin" | "disconnect") { 45 } else { 10 });
        let body = match action {
            "code" => serde_json::json!({ "action": action, "code": value }),
            _ => serde_json::json!({ "action": action, "provider": value }),
        };
        let v = self.ask_at_patiently("/auth/account", body, patience).await?;
        serde_json::from_value(v["answer"].clone()).map_err(|_| "the server's answer was not one this command knows (is it an older version?)".to_string())
    }
}

/// `agentmux-srv account`: 0 done, 1 not done, 3 could not.
pub(crate) async fn command(remote: crate::update_cli::Remote, action: Action) -> i32 {
    let mut clock = crate::update_cli::Clock::start();
    run(&remote, &mut crate::open_cli::Stdio, &mut clock, &action).await
}

#[cfg(test)]
#[path = "account_cli_tests.rs"]
mod tests;
