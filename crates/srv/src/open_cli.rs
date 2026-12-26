// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-srv open`: open a browser at a headless srv that serves its own UI.
//! SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI §3.
//!
//! It reads the key file (owner-only) and finds the server's port beside it, asks the server to prove
//! it holds that key and is bound to the address `open` is talking to (it never sends the key: see
//! [`crate::server::local_proof`]), asks srv for a one-time code, opens the browser at
//! `/auth/enter#<code>` (or prints the line with `--print`), then stays in the person's terminal:
//! it shows the check phrase of the session that code made and asks `[y/N]`. Only the session of
//! the code it minted can be confirmed, and there is no flag that answers for the person.
//!
//! Exit codes: 0 opened, 1 not opened (declined, expired, or nothing entered), 2 bad use,
//! 3 could not do it (no terminal, srv not reachable, key refused).

use std::io::IsTerminal;
use std::time::Duration;

use crate::config::{CliArgs, SrvCommand};
use crate::server::local_proof;

/// How long `open` waits for a browser to enter the code, and for the person to answer.
const STEP_LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(500);
/// How long srv has to answer one request, unless the ask says it needs longer.
pub(crate) const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// Runs `open` or `logout` and exits when that is what srv was started as; returns for any other start.
pub(crate) async fn exit_if_requested() {
    let Ok(cli) = <CliArgs as clap::Parser>::try_parse_from(std::env::args_os()) else { return };
    if let Some(SrvCommand::Pack { action }) = &cli.command {
        std::process::exit(crate::pack_cli::run(action));
    }
    if let Some(SrvCommand::VaultKey { action, file, secret_store, shared_dir, data_dir, instance_dir, home_dir, passphrase_file }) = &cli.command {
        std::process::exit(crate::vault_key_cli::run(
            action.clone(),
            file.clone(),
            *secret_store,
            shared_dir.clone(),
            data_dir.clone(),
            instance_dir.clone(),
            home_dir.clone(),
            passphrase_file.clone(),
        ));
    }
    if let Some(SrvCommand::ChannelImport { from, accounts, copy_oauth, agents, memory, vault, yes, secret_store, state_dir, data_dir, home_dir }) = &cli.command {
        std::process::exit(crate::channel_import_cli::run_command(crate::channel_import_cli::Args {
            from: from.clone(),
            accounts: *accounts,
            copy_oauth: *copy_oauth,
            agents: *agents,
            memory: *memory,
            vault: vault.clone(),
            yes: *yes,
            secret_store: *secret_store,
            state_dir: state_dir.clone(),
            data_dir: data_dir.clone(),
            home_dir: home_dir.clone(),
        }));
    }
    if matches!(cli.command, Some(SrvCommand::ProbeKeychain)) {
        use crate::identity::secret_store::KeychainProbe;
        let line = match crate::identity::secret_store::probe_keychain(Duration::from_secs(8)) {
            KeychainProbe::Works => "works".to_string(),
            KeychainProbe::Absent(why) => format!("absent: {why}"),
            KeychainProbe::NoAnswer => "no-answer".to_string(),
            KeychainProbe::RoundTripFailed(why) => format!("failed: {why}"),
        };
        println!("{line}");
        std::process::exit(if line == "works" { 0 } else { 1 });
    }
    if let Some(SrvCommand::Update { port, key_file, check, yes, version, now, rollback, offline }) = cli.command {
        if offline {
            let options = crate::update_cli::Options { check, yes, version, now, rollback };
            std::process::exit(crate::update_offline::command(options, port).await);
        }
        let remote = crate::update_cli::Remote { wavedata: cli.wavedata.clone(), port, key_file };
        std::process::exit(crate::update_cli::command(remote, crate::update_cli::Options { check, yes, version, now, rollback }).await);
    }
    if let Some(SrvCommand::Account { port, key_file, action, json, provider, print, yes }) = cli.command {
        let action = match action.as_str() {
            "sign-in" => crate::account_cli::Action::SignIn { provider, print },
            "sign-out" => crate::account_cli::Action::SignOut { yes },
            _ => crate::account_cli::Action::Status { json },
        };
        let remote = crate::update_cli::Remote { wavedata: cli.wavedata.clone(), port, key_file };
        std::process::exit(crate::account_cli::command(remote, action).await);
    }
    let end_session = match &cli.command {
        Some(SrvCommand::Sessions { end, .. }) => end.clone(),
        _ => None,
    };
    let (name, port, key_file, print, origin) = match cli.command {
        Some(SrvCommand::Open { port, key_file, print, origin }) => ("open", port, key_file, print, origin),
        Some(SrvCommand::Logout { port, key_file }) => ("logout", port, key_file, false, None),
        Some(SrvCommand::Sessions { port, key_file, .. }) => ("sessions", port, key_file, false, None),
        Some(SrvCommand::Shutdown { port, key_file }) => ("shutdown", port, key_file, false, None),
        Some(SrvCommand::Restart { port, key_file }) => ("restart", port, key_file, false, None),
        _ => return,
    };
    let code = match prepare(cli.wavedata.as_deref(), port, key_file, origin) {
        Ok(target) => match HttpServer::connect(&target).await {
            Ok(server) if name == "logout" => logout(&server).await,
            Ok(server) if name == "sessions" => sessions(&server, end_session.as_deref()).await,
            Ok(server) if name == "shutdown" => shutdown(&server).await,
            Ok(server) if name == "restart" => restart(&server).await,
            Ok(server) => run(&server, &target.origin, print, &mut Stdio).await,
            Err(e) => {
                eprintln!("agentmux-srv {name}: {e}");
                3
            }
        },
        Err(e) => {
            eprintln!("agentmux-srv {name}: {e}");
            3
        }
    };
    std::process::exit(code);
}

/// End every browser session of the server (`logout`): 0 done, 3 could not.
async fn logout(server: &HttpServer) -> i32 {
    match server.post("/auth/logout", serde_json::json!({})).await {
        Ok(v) => {
            let n = v["revoked"].as_u64().unwrap_or(0);
            println!("Disconnected {n} browser{}.", if n == 1 { "" } else { "s" });
            0
        }
        Err(e) => {
            eprintln!("agentmux-srv logout: {e}");
            3
        }
    }
}

/// What `sessions` does: with `end`, end the one live session that label names; without, print how many browsers are open,
/// then one `live <label> <confirmed unix> <last used unix> <ends unix>` line for each, then a line for each recent confirm
/// (`confirm <unix ms> <session> <how>`). 0 done, 1 no session of that label, 3 could not.
async fn sessions(server: &HttpServer, end: Option<&str>) -> i32 {
    if let Some(label) = end {
        return match server.post("/auth/sessions/end", serde_json::json!({ "session": label })).await {
            Ok(v) if v["ended"].as_bool() == Some(true) => {
                println!("Ended the browser session {label}. It signs in again with `agentmux open`.");
                0
            }
            Ok(_) => {
                println!("No browser session has the label {label}. `agentmux sessions` lists the live ones.");
                1
            }
            Err(e) => {
                eprintln!("agentmux-srv sessions: {e}");
                3
            }
        };
    }
    match server.post("/auth/sessions", serde_json::json!({})).await {
        Ok(v) => match v["sessions"].as_u64() {
            Some(n) => {
                println!("{n}");
                for s in v["live"].as_array().into_iter().flatten() {
                    println!(
                        "live {} {} {} {}",
                        s["id"].as_str().unwrap_or("-"),
                        s["confirmed_unix"].as_u64().unwrap_or(0),
                        s["last_used_unix"].as_u64().unwrap_or(0),
                        s["ends_unix"].as_u64().unwrap_or(0)
                    );
                }
                for c in v["confirms"].as_array().into_iter().flatten() {
                    println!("confirm {} {} {}", c["at_unix_ms"].as_u64().unwrap_or(0), c["session"].as_str().unwrap_or("?"), c["how"].as_str().unwrap_or("?"));
                }
                0
            }
            None => {
                eprintln!("agentmux-srv sessions: the server's answer had no count");
                3
            }
        },
        Err(e) => {
            eprintln!("agentmux-srv sessions: {e}");
            3
        }
    }
}

/// Ask the server to shut down (`shutdown`): 0 it said it is stopping, 3 could not.
async fn shutdown(server: &HttpServer) -> i32 {
    match server.post("/auth/shutdown", serde_json::json!({})).await {
        Ok(v) if v["stopping"].as_bool() == Some(true) => 0,
        Ok(_) => {
            eprintln!("agentmux-srv shutdown: the server did not say it is stopping");
            3
        }
        Err(e) => {
            eprintln!("agentmux-srv shutdown: {e}");
            3
        }
    }
}

/// Ask the server to start a restart outside its panes (`restart`): 0 it did, 3 it could not.
async fn restart(server: &HttpServer) -> i32 {
    match server.post("/auth/restart", serde_json::json!({})).await {
        Ok(v) if v["restarting"].as_bool() == Some(true) => 0,
        Ok(_) => {
            eprintln!("agentmux-srv restart: the server could not start the restart");
            3
        }
        Err(e) => {
            eprintln!("agentmux-srv restart: {e}");
            3
        }
    }
}

pub(crate) struct Target {
    port: u16,
    key: String,
    /// What the browser opens: srv's own address, or the declared tunnel end.
    origin: String,
}

pub(crate) fn prepare(wavedata: Option<&std::path::Path>, port: Option<u16>, key_file: Option<std::path::PathBuf>, origin: Option<String>) -> Result<Target, String> {
    // Before anything is read: a line that carries a live code is never opened at any other page.
    let declared = origin
        .map(|o| crate::headless::normalize_public_origin(&o).map_err(|e| format!("--origin {o:?}: {e}")))
        .transpose()?;
    let path = match key_file {
        Some(p) => p,
        None => crate::headless::key_file_path(wavedata)?,
    };
    let key = crate::headless::read_key_file(&path).map_err(|e| format!("{e} (is the server started here, with this data folder?)"))?;
    let port = match port {
        Some(p) => p,
        None => crate::headless::read_port_file(&path)?,
    };
    let origin = declared.unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
    Ok(Target { port, key, origin })
}

/// The line the browser is opened at. The code is in the fragment, which is never sent.
pub(crate) fn sign_in_url(origin: &str, code: &str) -> String {
    format!("{}/auth/enter#{code}", origin.trim_end_matches('/'))
}

/// A narrow terminal wraps the long line above and a copy of it breaks: the same page by a short address and the code on its own
/// line, pasted into the page.
fn say_short_form<T: Terminal>(terminal: &mut T, origin: &str, code: &str) {
    terminal.say(&format!("If the line wraps and will not copy, open {}/auth/enter in your own browser and paste this code there:", origin.trim_end_matches('/')));
    terminal.say(code);
}

/// Does a Linux session have a screen a browser could open on? A `BROWSER` of the person's own counts too.
pub(crate) fn linux_has_screen(set: impl Fn(&str) -> bool) -> bool {
    set("DISPLAY") || set("WAYLAND_DISPLAY") || set("BROWSER")
}

/// `y` or `yes` is yes; anything else, including a bare Enter, is no.
pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// What srv says about the code `open` minted.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Unused,
    Entered(String),
    Gone,
}

/// srv, as `open` talks to it (a trait so the flow is tested without a network).
pub(crate) trait Server {
    async fn mint_code(&self) -> Result<String, String>;
    async fn entry(&self, code: &str) -> Result<Entry, String>;
    /// True when a session of that code was waiting for the answer.
    async fn answer(&self, code: &str, accept: bool) -> Result<bool, String>;
}

/// The person's terminal.
pub(crate) trait Terminal {
    fn is_terminal(&self) -> bool;
    fn say(&mut self, line: &str);
    /// One line the person types, or `None` at the time limit, at the end of input or on Ctrl-C.
    async fn ask(&mut self, prompt: &str, limit: Duration) -> Option<String>;
    /// Open the browser at `url`; `false` when none could be opened. It waits a moment to see whether the program stayed, so it
    /// is async: it must not hold up the runtime's thread while the terminal's other work (the timer, Ctrl-C) waits.
    async fn open_browser(&mut self, url: &str) -> bool;
}

pub(crate) async fn run<S: Server, T: Terminal>(server: &S, origin: &str, print: bool, terminal: &mut T) -> i32 {
    if !terminal.is_terminal() {
        terminal.say("agentmux-srv open: it needs a terminal, because you confirm the page there.");
        return 3;
    }
    let code = match server.mint_code().await {
        Ok(code) => code,
        Err(e) => {
            terminal.say(&format!("agentmux-srv open: {e}"));
            return 3;
        }
    };
    let url = sign_in_url(origin, &code);
    if print {
        terminal.say("Open this line in your own browser within a minute (it works once):");
        terminal.say(&url);
        say_short_form(terminal, origin, &code);
    } else if terminal.open_browser(&url).await {
        terminal.say("Opened your browser. Its page shows a short phrase of words. If no window appears, run `agentmux open --print` and open the line it prints in your own browser.");
    } else {
        terminal.say("Could not open a browser. Open this line in your own browser within a minute (it works once):");
        terminal.say(&url);
        say_short_form(terminal, origin, &code);
    }

    // Wait for a browser to enter the code.
    let started = tokio::time::Instant::now();
    let phrase = loop {
        match server.entry(&code).await {
            Ok(Entry::Entered(phrase)) => break phrase,
            Ok(Entry::Unused) if started.elapsed() < STEP_LIMIT => tokio::time::sleep(POLL).await,
            Ok(Entry::Unused | Entry::Gone) => {
                terminal.say("No browser reached the page in time. Run `agentmux open` again, or `agentmux open --print` to get a line to open in your own browser.");
                return 1;
            }
            Err(e) => {
                terminal.say(&format!("agentmux-srv open: {e}"));
                return 3;
            }
        }
    };

    terminal.say("A browser has reached the page. Compare its phrase with the one below, and answer y only if they match: that keeps another user of this computer from opening your AgentMux.");
    let prompt = format!("Phrase: \"{phrase}\". Does your browser page show the same? [y/N] ");
    let answer = terminal.ask(&prompt, STEP_LIMIT).await;
    let accept = answer.as_deref().is_some_and(is_yes);
    if answer.is_none() {
        // No answer is no: the page is not let in. Say that, not that someone else used the code.
        let _ = server.answer(&code, false).await;
        terminal.say("No answer came in time, so the page was not let in. Run `agentmux open` again.");
        return 1;
    }
    match server.answer(&code, accept).await {
        Ok(true) if accept => {
            terminal.say("Done. The browser is open to AgentMux.");
            0
        }
        Ok(true) => {
            terminal.say("Discarded. If your browser did not show that phrase, someone else used the code. Run it again with --print and paste the line into your own browser.");
            1
        }
        Ok(false) => {
            terminal.say("That page was no longer waiting. Run it again.");
            1
        }
        Err(e) => {
            terminal.say(&format!("agentmux-srv open: {e}"));
            3
        }
    }
}

// ---- The real server and terminal ----

/// srv over HTTP, on a channel srv has proved it holds the key on.
pub(crate) struct HttpServer {
    client: reqwest::Client,
    base: String,
    bound: String,
    key: String,
    origin: String,
    channel: std::sync::Mutex<local_proof::Client>,
    /// How long one request may wait for srv's answer.
    patience: Duration,
}

impl HttpServer {
    /// Reach the server at `127.0.0.1:<port>` and have it prove, before anything else is sent, that it
    /// holds this key and is bound to exactly that address. The key is never sent, to this listener or
    /// any other; a listener that is not this key's server sees one random nonce.
    pub(crate) async fn connect(target: &Target) -> Result<HttpServer, String> {
        // No proxy for a loopback address; the Host header is the address, as srv requires.
        let client = crate::http_client::builder().no_proxy().timeout(ANSWER_LIMIT).build().map_err(|e| format!("could not build an http client: {e}"))?;
        let bound = format!("127.0.0.1:{}", target.port);
        let base = format!("http://{bound}");
        let channel = Self::hello(&client, &base, &bound, &target.key, &target.origin).await?;
        Ok(HttpServer { client, base, bound, key: target.key.clone(), origin: target.origin.clone(), channel: std::sync::Mutex::new(channel), patience: ANSWER_LIMIT })
    }

    /// The same server, with `patience` to answer each request.
    pub(crate) fn waiting_up_to(mut self, patience: Duration) -> HttpServer {
        self.patience = patience;
        self
    }

    /// One hello: a channel srv has proved itself on, at the address `open` is talking to.
    async fn hello(client: &reqwest::Client, base: &str, bound: &str, key: &str, origin: &str) -> Result<local_proof::Client, String> {
        let nonce = local_proof::new_nonce();
        let resp = client
            .post(format!("{base}/auth/hello"))
            .json(&serde_json::json!({ "nonce": nonce }))
            .send()
            .await
            .map_err(|_| format!("could not reach srv at {base} (is it running, and is that its web port?)"))?;
        let not_this_server = || format!("the listener at {bound} did not prove it holds this key file's key, so nothing was sent to it: it is not the server this key file belongs to (check the port, or whether the server restarted)");
        if !resp.status().is_success() {
            return Err(not_this_server());
        }
        let v: serde_json::Value = resp.json().await.map_err(|_| not_this_server())?;
        let text = |name: &str| v[name].as_str().map(str::to_string);
        let (Some(channel), Some(srv_nonce), Some(declared), Some(proof)) = (text("channel"), text("nonce"), text("declared"), text("proof")) else {
            return Err(not_this_server());
        };
        let channel = local_proof::Client::accept(key.as_bytes(), &nonce, bound, local_proof::HelloReply { channel, nonce: srv_nonce, declared, proof })
            .map_err(|_| not_this_server())?;
        // The browser is opened only at an address this server proved is its own.
        if origin != base && channel.declared() != Some(origin) {
            return Err(format!("--origin {origin} is not an address this server accepts (it accepts {base}{})", channel.declared().map(|d| format!(" and {d}")).unwrap_or_default()));
        }
        Ok(channel)
    }

    /// One signed request, sent once: the status, the answer's proof, the answer and the request's number.
    async fn send(&self, path: &str, bytes: &[u8]) -> Result<(reqwest::StatusCode, Option<String>, Vec<u8>, u64), String> {
        let signed = self.channel.lock().unwrap_or_else(|e| e.into_inner()).sign("POST", path, bytes);
        let resp = self
            .client
            .post(format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .header(local_proof::CHANNEL_HEADER, &signed.channel)
            .header(local_proof::SEQ_HEADER, signed.seq.to_string())
            .header(local_proof::PROOF_HEADER, &signed.proof)
            .timeout(self.patience)
            .body(bytes.to_vec())
            .send()
            .await
            .map_err(|_| format!("could not reach srv at {} (is it running, and is that its web port?)", self.base))?;
        let status = resp.status();
        let proof = resp.headers().get(local_proof::PROOF_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
        let answer = resp.bytes().await.map_err(|_| "srv answered something unexpected".to_string())?;
        Ok((status, proof, answer.to_vec(), signed.seq))
    }

    pub(crate) async fn post(&self, path: &str, body: serde_json::Value) -> Result<serde_json::Value, String> {
        let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        let mut begun_again = false;
        loop {
            let (status, proof, answer, seq) = self.send(path, &bytes).await?;
            if !status.is_success() {
                // The first request on a channel can find it replaced, when other callers' hellos filled srv's
                // table between this one and the request: begin once more, then give up.
                if seq == 1 && !begun_again {
                    begun_again = true;
                    let fresh = Self::hello(&self.client, &self.base, &self.bound, &self.key, &self.origin).await?;
                    *self.channel.lock().unwrap_or_else(|e| e.into_inner()) = fresh;
                    continue;
                }
                return Err("srv did not accept this (it may have restarted: run `agentmux-srv open` again)".into());
            }
            let proved = proof.is_some_and(|p| self.channel.lock().unwrap_or_else(|e| e.into_inner()).answer_ok(seq, status.as_u16(), &answer, &p));
            if !proved {
                return Err("srv's answer did not carry the proof of the key, so it was not used".into());
            }
            return serde_json::from_slice(&answer).map_err(|_| "srv answered something unexpected".to_string());
        }
    }
}

impl Server for HttpServer {
    async fn mint_code(&self) -> Result<String, String> {
        let v = self.post("/auth/code", serde_json::json!({})).await?;
        v["code"].as_str().map(str::to_string).ok_or_else(|| "srv answered no code".to_string())
    }

    async fn entry(&self, code: &str) -> Result<Entry, String> {
        let v = self.post("/auth/pending", serde_json::json!({ "code": code })).await?;
        Ok(match (v["state"].as_str(), v["phrase"].as_str()) {
            (Some("unused"), _) => Entry::Unused,
            (Some("entered"), Some(phrase)) => Entry::Entered(phrase.to_string()),
            _ => Entry::Gone,
        })
    }

    async fn answer(&self, code: &str, accept: bool) -> Result<bool, String> {
        let v = self.post("/auth/confirm", serde_json::json!({ "code": code, "accept": accept })).await?;
        if let Some(refused) = v["refused"].as_str() {
            return Err(refused.to_string());
        }
        Ok(v["found"].as_bool().unwrap_or(false))
    }
}

pub(crate) struct Stdio;

impl Terminal for Stdio {
    fn is_terminal(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    }

    fn say(&mut self, line: &str) {
        println!("{line}");
    }

    async fn ask(&mut self, prompt: &str, limit: Duration) -> Option<String> {
        use std::io::Write;
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let read = tokio::task::spawn_blocking(|| {
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(n) if n > 0 => Some(line),
                _ => None,
            }
        });
        tokio::select! {
            line = read => line.ok().flatten(),
            _ = tokio::time::sleep(limit) => None,
            _ = tokio::signal::ctrl_c() => None,
        }
    }

    async fn open_browser(&mut self, url: &str) -> bool {
        use agentmux_common::win32::NoWindow;
        use std::process::{Command, Stdio};
        if !cfg!(any(target_os = "macos", windows)) {
            // A server reached over ssh has no screen: a launcher would try a text browser inside this terminal, or fail late.
            if !linux_has_screen(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty())) {
                return false;
            }
            // Omarchy's own launcher, `xdg-open`, then `gio open`, each given a moment to fail (agentmux_common::open_url).
            let url = url.to_string();
            let opened = tokio::task::spawn_blocking(move || {
                agentmux_common::open_url::open_url(&url, Duration::from_secs(2), crate::backend::pane_env::sanitize_external_std_command).is_ok()
            });
            return opened.await.unwrap_or(false);
        }
        let mut cmd = if cfg!(target_os = "macos") {
            let mut c = Command::new("open");
            c.arg(url);
            c
        } else {
            let mut c = Command::new("rundll32");
            c.args(["url.dll,FileProtocolHandler", url]);
            c
        };
        // The browser needs nothing of this instance's identity or key.
        crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
        let Ok(mut child) = cmd.no_window().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
        // A program that starts and fails at once (no browser installed, no screen) did not open one: the line is then shown.
        // One that is still running after a moment is the browser itself, or is handing the line to it.
        for _ in 0..8 {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) => tokio::time::sleep(Duration::from_millis(250)).await,
                Err(_) => return false,
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "open_cli_tests.rs"]
mod tests;
