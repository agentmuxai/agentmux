// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux setup`: the choices of a first run, as questions in a terminal or as flags. What to do is
//! decided here ([`plan`], with no side effect, so every rule has a test); doing it is `main`'s.
//! A question with a flag is not asked. `--yes` takes the current choice (the defaults on a first
//! run) for every question that has no flag, and with no terminal and no `--yes` setup refuses
//! rather than guess.

use clap::Args;

use crate::settings::{check_port, SecretStore, Settings};

#[derive(Args, Debug, Clone, Default)]
pub struct SetupArgs {
    /// Only look: say what this computer has for the first run and what each goal still needs, ask nothing and change
    /// nothing. Exit 0 when every step is done, 1 when one is left.
    #[arg(long, conflicts_with_all = ["yes", "service", "no_service", "lan", "no_lan", "no_start", "no_open", "port", "secret_store", "leave_secrets", "public_origin", "srv_bin", "web_dir"])]
    pub check: bool,
    /// With --check: print the steps as JSON.
    #[arg(long, requires = "check")]
    pub json: bool,
    /// With --check: what you want to do first (`agent`, `container`); the agent goal when none is named.
    #[arg(long, value_enum, requires = "check")]
    pub goal: Vec<super::first_run::Goal>,
    /// Take the current choice, or the default, for every question without a flag.
    #[arg(long)]
    pub yes: bool,
    /// The web port the browser opens.
    #[arg(long)]
    pub port: Option<u16>,
    /// Where the server keeps secrets.
    #[arg(long, value_enum)]
    pub secret_store: Option<SecretStore>,
    /// Change where secrets are kept although the connected accounts, the cloud sign-in and the Vault's key saved in the
    /// old place will not be found in the new one.
    #[arg(long)]
    pub leave_secrets: bool,
    /// The address a browser reaches the server on when it is not the server's own: `http://127.0.0.1:<port>`.
    #[arg(long)]
    pub public_origin: Option<String>,
    /// Start the server at every login (a user service).
    #[arg(long, conflicts_with = "no_service")]
    pub service: bool,
    /// Do not install a service.
    #[arg(long)]
    pub no_service: bool,
    /// Let other AgentMux computers on the local network find this one (turns on `network:lan_discovery`).
    #[arg(long, conflicts_with = "no_lan")]
    pub lan: bool,
    /// Keep this computer off the local network (turns off `network:lan_discovery`).
    #[arg(long)]
    pub no_lan: bool,
    /// Do not start the server now.
    #[arg(long)]
    pub no_start: bool,
    /// Do not open AgentMux in your browser at the end.
    #[arg(long)]
    pub no_open: bool,
    /// The server program (default: `agentmux-srv` beside this command).
    #[arg(long, value_name = "FILE")]
    pub srv_bin: Option<std::path::PathBuf>,
    /// The built web UI (default: `web` beside the install's `bin` folder).
    #[arg(long, value_name = "DIR")]
    pub web_dir: Option<std::path::PathBuf>,
}

/// What the person's answers come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub settings: Settings,
    pub service: bool,
    /// The local network choice (`network:lan_discovery`) when it was named or asked; `None` leaves the setting as it is.
    pub lan: Option<bool>,
    pub start: bool,
    pub open: bool,
}

/// The person, or a script standing in for them in a test.
pub trait Ask {
    /// Is there a terminal to ask on?
    fn interactive(&self) -> bool;
    fn yes_no(&mut self, question: &str, default: bool) -> bool;
    /// A line of text; an empty answer is the default.
    fn line(&mut self, question: &str, default: &str) -> String;
    /// A line to the person, between the questions (what was wrong with an answer, before it is asked again).
    fn note(&mut self, _line: &str) {}
}

/// How many times a question is asked again after an answer that is not one.
const TRIES: usize = 3;

// The questions. The first line is the question; the lines under it say what each answer means. A terminal shows the default
// after the first line.
const PORT_QUESTION: &str = "Web port
  The address you open in your browser uses this port, and the next one is used too.";
const SECRETS_QUESTION: &str = "Where should secrets (API keys and connected accounts) be kept?
  file      owner-only files in this server's folder, for a server with no keychain
  keychain  this machine's keychain, where the desktop app keeps them";
const SERVICE_QUESTION: &str = "Start AgentMux at every login?
  It runs as you, with no administrator or root rights.";
const LAN_QUESTION: &str = "Let other AgentMux computers on your local network find this one?
  They still need your approval to pair. Your firewall must also let them in; AgentMux does not change it from here.";
const OPEN_QUESTION: &str = "Open AgentMux in your browser now?
  This opens your browser at this server's address. The page shows a short phrase; you check it matches the one here, which keeps another user of this computer from opening your AgentMux.";

/// Will setup ask questions on this terminal? Not with `--yes`, and not with no terminal.
pub fn asks(args: &SetupArgs) -> bool {
    Terminal.interactive() && !args.yes
}

/// What setup would do, from the flags, the current settings and the answers.
pub fn plan(args: &SetupArgs, current: &Settings, service_supported: bool, service_installed: bool, current_lan: bool, ask: &mut impl Ask) -> Result<Plan, String> {
    if !ask.interactive() && !args.yes {
        return Err("setup asks questions and there is no terminal: add --yes to take the defaults, and give each choice as a flag (--port, --secret-store, --service or --no-service)".into());
    }
    let asking = ask.interactive() && !args.yes;

    let port = match (args.port, asking) {
        (Some(p), _) => p,
        (None, false) => current.port,
        (None, true) => ask_port(ask, current.port)?,
    };
    check_port(port)?;

    let secret_store = match (args.secret_store, asking) {
        (Some(s), _) => s,
        (None, false) => current.secret_store,
        (None, true) => ask_secret_store(ask, current.secret_store)?,
    };
    if let Some(origin) = &args.public_origin {
        check_public_origin(origin)?;
    }
    let public_origin = args.public_origin.clone().or_else(|| current.public_origin.clone());

    let service = if !service_supported || args.no_service {
        false
    } else if args.service {
        true
    } else if asking {
        ask.yes_no(SERVICE_QUESTION, true)
    } else {
        // Not named and not asked: the service stays as it is, so a rerun changes only what it is told to.
        service_installed
    };
    // The local network, a choice the desktop app has as a setting too: named by a flag, asked, or left as it is.
    let lan = if args.lan {
        Some(true)
    } else if args.no_lan {
        Some(false)
    } else if asking {
        Some(ask.yes_no(LAN_QUESTION, current_lan))
    } else {
        None
    };
    let start = !args.no_start;
    // Opening the browser needs the person at a terminal to confirm the page; a script is told the command instead.
    let open = start && !args.no_open && ask.interactive() && (!asking || ask.yes_no(OPEN_QUESTION, true));
    Ok(Plan { settings: Settings { port, secret_store, public_origin }, service, lan, start, open })
}

/// Whether a change of secret store from `from` to `to` may be made. Nothing is copied, so on a channel a server has `ran`
/// on, what was saved in the old store is not found in the new one: it takes `--leave-secrets` or the person's yes. A file
/// store that holds nothing (`files_hold`) leaves nothing behind; a keychain is not looked into, so it may hold something.
pub fn check_store_change(args: &SetupArgs, from: SecretStore, to: SecretStore, ran: bool, files_hold: bool, ask: &mut impl Ask) -> Result<(), String> {
    if from == to || !ran || (from == SecretStore::File && !files_hold) || args.leave_secrets {
        return Ok(());
    }
    let words = |s: SecretStore| if s == SecretStore::Keychain { "the keychain" } else { "owner-only files" };
    let missing = format!(
        "Secrets are kept in {} now. The connected accounts, the cloud sign-in and the Vault's key saved there will not be found in {}: nothing is copied. Switching back finds them again.",
        words(from),
        words(to)
    );
    if ask.interactive() && !args.yes && ask.yes_no(&format!("{missing}\n  Change where secrets are kept anyway?"), false) {
        return Ok(());
    }
    Err(format!("{missing} Nothing was changed: keep `--secret-store {}`, or add --leave-secrets to change it anyway.", from.flag()))
}

fn parse_port(text: &str) -> Result<u16, String> {
    text.trim().parse::<u16>().map_err(|_| format!("{:?} is not a port number", text.trim()))
}

/// The web port: a mistyped answer says what is wrong and is asked again, up to [`TRIES`] times in all.
fn ask_port(ask: &mut impl Ask, current: u16) -> Result<u16, String> {
    let mut last = String::new();
    for _ in 0..TRIES {
        match parse_port(&ask.line(PORT_QUESTION, &current.to_string())).and_then(check_port) {
            Ok(port) => return Ok(port),
            Err(e) => {
                ask.note(&format!("{e}. Type a number from 1024 to 65534, or just press Enter for {current}."));
                last = e;
            }
        }
    }
    Err(last)
}

/// Where secrets are kept: `file` or `keychain`, in any case; anything else is asked again, up to [`TRIES`] times in all.
fn ask_secret_store(ask: &mut impl Ask, current: SecretStore) -> Result<SecretStore, String> {
    let mut last = String::new();
    for _ in 0..TRIES {
        let answer = ask.line(SECRETS_QUESTION, current.flag());
        match answer.trim().to_ascii_lowercase().as_str() {
            "file" => return Ok(SecretStore::File),
            "keychain" => return Ok(SecretStore::Keychain),
            other => {
                ask.note(&format!("{other:?} is neither `file` nor `keychain`. Type one of them, or just press Enter for {}.", current.flag()));
                last = format!("{other:?} is neither `file` nor `keychain`");
            }
        }
    }
    Err(last)
}

/// `--public-origin` is held to the rule the server holds it to: `http://127.0.0.1:<port>`.
fn check_public_origin(origin: &str) -> Result<(), String> {
    let rest = origin.strip_prefix("http://127.0.0.1:").ok_or_else(|| format!("--public-origin {origin:?}: must be http://127.0.0.1:<port>"))?;
    rest.parse::<u16>().ok().filter(|p| *p != 0).map(|_| ()).ok_or_else(|| format!("--public-origin {origin:?}: must be http://127.0.0.1:<port>"))
}

/// The person's terminal.
pub struct Terminal;

impl Ask for Terminal {
    fn interactive(&self) -> bool {
        use std::io::IsTerminal;
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    }

    fn yes_no(&mut self, question: &str, default: bool) -> bool {
        for _ in 0..TRIES {
            let answer = self.line_with(question, if default { "Y/n" } else { "y/N" }, "");
            match answer.trim().to_ascii_lowercase().as_str() {
                "" => return default,
                "y" | "yes" => return true,
                "n" | "no" => return false,
                other => println!("{other:?} is not yes or no. Type y or n, or just press Enter for {}.", if default { "yes" } else { "no" }),
            }
        }
        // Three answers that were neither: nothing is done that the person did not clearly ask for.
        false
    }

    fn note(&mut self, line: &str) {
        println!("{line}");
    }

    fn line(&mut self, question: &str, default: &str) -> String {
        self.line_with(question, default, default)
    }
}

impl Terminal {
    /// A blank line, the question with its choice in brackets after the first line, then a prompt on a line of its own.
    fn line_with(&mut self, question: &str, shown: &str, default: &str) -> String {
        use std::io::Write;
        print!("{}", format_question(question, shown));
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(n) if n > 0 && !line.trim().is_empty() => line.trim().to_string(),
            _ => default.to_string(),
        }
    }
}

/// How a question looks on the terminal: a blank line before it, the first line of the question followed by what Enter takes
/// (when that is known), the lines that explain the answers as they were written, and `> ` to type after.
fn format_question(question: &str, shown: &str) -> String {
    let (first, rest) = question.split_once('\n').unwrap_or((question, ""));
    let choice = if shown.is_empty() { String::new() } else { format!(" [{shown}]") };
    let rest = if rest.is_empty() { String::new() } else { format!("{rest}\n") };
    format!("\n{first}{choice}\n{rest}> ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_a_line_with_its_default_the_lines_that_explain_it_and_a_prompt() {
        let text = format_question(SECRETS_QUESTION, "keychain");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "", "a blank line first");
        assert_eq!(lines[1], "Where should secrets (API keys and connected accounts) be kept? [keychain]");
        assert!(lines[2].starts_with("  file ") && lines[3].starts_with("  keychain "), "one line for each answer: {lines:?}");
        assert_eq!(lines[4], "> ");
        assert_eq!(format_question("Name", ""), "\nName\n> ", "no default, no brackets");
        assert!(format_question(OPEN_QUESTION, "Y/n").contains("Open AgentMux in your browser now? [Y/n]\n  This opens"));
    }

    #[test]
    fn no_question_speaks_of_signing_in_to_agentmux() {
        for q in [PORT_QUESTION, SECRETS_QUESTION, SERVICE_QUESTION, LAN_QUESTION, OPEN_QUESTION] {
            assert!(!q.to_ascii_lowercase().contains("sign"), "{q}");
            assert!(q.lines().next().unwrap().len() < 80, "the question is a short line: {q}");
        }
        assert!(OPEN_QUESTION.contains("browser") && OPEN_QUESTION.contains("matches") && OPEN_QUESTION.contains("another user"), "it says what it does and what it is for");
    }

    /// Answers in order; a question asked more often than answers were given is a test failure.
    struct Script {
        terminal: bool,
        answers: Vec<&'static str>,
        asked: Vec<String>,
        notes: Vec<String>,
    }

    impl Script {
        fn new(terminal: bool, answers: &[&'static str]) -> Script {
            Script { terminal, answers: answers.iter().rev().copied().collect(), asked: Vec::new(), notes: Vec::new() }
        }
        fn next(&mut self, question: &str) -> &'static str {
            self.asked.push(question.to_string());
            self.answers.pop().expect("asked more than the script answers")
        }
    }

    impl Ask for Script {
        fn interactive(&self) -> bool {
            self.terminal
        }
        fn yes_no(&mut self, question: &str, default: bool) -> bool {
            match self.next(question) {
                "" => default,
                a => a == "y",
            }
        }
        fn line(&mut self, question: &str, default: &str) -> String {
            match self.next(question) {
                "" => default.to_string(),
                a => a.to_string(),
            }
        }
        fn note(&mut self, line: &str) {
            self.notes.push(line.to_string());
        }
    }

    fn flags(f: impl FnOnce(&mut SetupArgs)) -> SetupArgs {
        let mut a = SetupArgs::default();
        f(&mut a);
        a
    }

    #[test]
    fn with_no_terminal_and_no_yes_setup_refuses_and_asks_nothing() {
        let mut ask = Script::new(false, &[]);
        let e = plan(&SetupArgs::default(), &Settings::default(), true, false, false, &mut ask).unwrap_err();
        assert!(e.contains("--yes") && e.contains("no terminal"), "{e}");
        assert!(ask.asked.is_empty());
    }

    #[test]
    fn yes_with_no_terminal_takes_the_defaults_and_leaves_the_service_as_it_is() {
        let mut ask = Script::new(false, &[]);
        let p = plan(&flags(|a| a.yes = true), &Settings::default(), true, false, false, &mut ask).unwrap();
        assert_eq!(p, Plan { settings: Settings::default(), service: false, lan: None, start: true, open: false });
        assert!(ask.asked.is_empty(), "nothing is asked");
        let p = plan(&flags(|a| a.yes = true), &Settings::default(), true, true, false, &mut Script::new(false, &[])).unwrap();
        assert!(p.service, "an installed service is kept by a rerun that does not name it");
        let p = plan(&flags(|a| a.port = Some(7500)), &Settings::default(), true, false, false, &mut Script::new(false, &[])).unwrap_err();
        assert!(p.contains("--yes"), "{p}");
    }

    #[test]
    fn the_documented_script_line_is_what_it_says() {
        let a = flags(|a| {
            a.yes = true;
            a.port = Some(7380);
            a.secret_store = Some(SecretStore::File);
            a.service = true;
            a.no_open = true;
        });
        let p = plan(&a, &Settings::default(), true, false, false, &mut Script::new(false, &[])).unwrap();
        assert_eq!((p.settings.port, p.settings.secret_store, p.service, p.start, p.open), (7380, SecretStore::File, true, true, false));
    }

    #[test]
    fn yes_keeps_what_an_earlier_run_chose() {
        let current = Settings { port: 7500, secret_store: SecretStore::Keychain, public_origin: Some("http://127.0.0.1:9000".into()) };
        let p = plan(&flags(|a| a.yes = true), &current, true, false, false, &mut Script::new(true, &[])).unwrap();
        assert_eq!(p.settings, current);
    }

    #[test]
    fn a_flag_is_not_asked_and_the_rest_are() {
        let mut ask = Script::new(true, &["keychain", "n", "", ""]);
        let p = plan(&flags(|a| a.port = Some(7400)), &Settings::default(), true, false, false, &mut ask).unwrap();
        assert_eq!(p.settings.port, 7400);
        assert_eq!(p.settings.secret_store, SecretStore::Keychain);
        assert!(!p.service, "the person said no to the service");
        assert_eq!(p.lan, Some(false), "the person took the default: off the local network");
        assert!(p.open, "the person took the default: open the browser now");
        assert_eq!(ask.asked.len(), 4, "secret store, service, local network, open the browser: {:?}", ask.asked);
        assert!(ask.asked.iter().all(|q| !q.contains("Web port")), "the port had a flag");
    }

    #[test]
    fn the_local_network_is_a_flag_a_question_or_left_alone() {
        // Named: not asked.
        let mut ask = Script::new(true, &["", "", "", ""]);
        let p = plan(&flags(|a| a.lan = true), &Settings::default(), true, false, false, &mut ask).unwrap();
        assert_eq!(p.lan, Some(true));
        assert!(ask.asked.iter().all(|q| !q.contains("local network")), "{:?}", ask.asked);
        let p = plan(&flags(|a| a.no_lan = true), &Settings::default(), true, false, true, &mut Script::new(true, &["", "", "", ""])).unwrap();
        assert_eq!(p.lan, Some(false));
        // Asked: the answer, and the default is what the setting is now.
        let mut ask = Script::new(true, &["", "", "", "y", ""]);
        let p = plan(&SetupArgs::default(), &Settings::default(), true, false, false, &mut ask).unwrap();
        assert_eq!(p.lan, Some(true));
        let p = plan(&SetupArgs::default(), &Settings::default(), true, false, true, &mut Script::new(true, &["", "", "", "", ""])).unwrap();
        assert_eq!(p.lan, Some(true), "Enter keeps it on");
        // `--yes` and a script that names nothing leave the setting as it is.
        let p = plan(&flags(|a| a.yes = true), &Settings::default(), true, false, true, &mut Script::new(false, &[])).unwrap();
        assert_eq!(p.lan, None);
        assert!(SetupArgs::try_parse_from_flags(&["--lan", "--no-lan"]).is_err(), "the two flags exclude each other");
    }

    #[test]
    fn check_only_looks_so_it_takes_no_flag_that_changes_or_chooses_anything() {
        assert!(SetupArgs::try_parse_from_flags(&["--check", "--json", "--goal", "agent", "--goal", "container"]).is_ok());
        for flag in [&["--yes"][..], &["--service"], &["--lan"], &["--no-start"], &["--port", "7500"], &["--secret-store", "files"], &["--public-origin", "http://127.0.0.1:7500"], &["--srv-bin", "x"], &["--web-dir", "y"]] {
            let args = [&["--check"][..], flag].concat();
            assert!(SetupArgs::try_parse_from_flags(&args).is_err(), "--check with {flag:?} is refused, not half ignored");
        }
        assert!(SetupArgs::try_parse_from_flags(&["--json"]).is_err(), "--json is for --check");
    }

    #[test]
    fn an_empty_answer_keeps_the_current_choice() {
        let current = Settings { port: 7555, ..Settings::default() };
        let mut ask = Script::new(true, &["", "", "", "", ""]);
        let p = plan(&SetupArgs::default(), &current, true, false, false, &mut ask).unwrap();
        assert_eq!(p.settings.port, 7555);
        assert_eq!(p.settings.secret_store, SecretStore::File);
        assert!(p.service && p.start && p.open);
    }

    #[test]
    fn a_port_or_store_that_is_not_one_is_refused_before_anything_is_changed() {
        for bad in [80u16, 1023, 65535] {
            let e = plan(&flags(|a| {
                a.yes = true;
                a.port = Some(bad);
            }), &Settings::default(), true, false, false, &mut Script::new(false, &[])).unwrap_err();
            assert!(e.contains("1024 to 65534"), "{bad}: {e}");
        }
        let e = plan(&SetupArgs::default(), &Settings::default(), true, false, false, &mut Script::new(true, &["seven thousand", "7k", "-1"])).unwrap_err();
        assert!(e.contains("not a port number"), "{e}");
        let e = plan(&SetupArgs::default(), &Settings::default(), true, false, false, &mut Script::new(true, &["", "vault", "vault", "vault"])).unwrap_err();
        assert!(e.contains("neither"), "{e}");
    }

    #[test]
    fn a_mistyped_answer_is_said_and_asked_again_and_the_next_one_is_taken() {
        let mut ask = Script::new(true, &["seven thousand", "80", "7400", "Vault", "KeyChain", "", "", ""]);
        let p = plan(&SetupArgs::default(), &Settings::default(), true, false, false, &mut ask).unwrap();
        assert_eq!((p.settings.port, p.settings.secret_store), (7400, SecretStore::Keychain));
        assert_eq!(ask.notes.len(), 3, "what was wrong with each: {:?}", ask.notes);
        assert!(ask.notes[0].contains("not a port number") && ask.notes[0].contains("1024 to 65534"), "{:?}", ask.notes);
        assert!(ask.notes[1].contains("1024 to 65534"), "{:?}", ask.notes);
        assert!(ask.notes[2].contains("`file` nor `keychain`") && ask.notes[2].contains("Enter"), "{:?}", ask.notes);
    }

    #[test]
    fn the_public_origin_is_held_to_the_loopback_rule() {
        for ok in ["http://127.0.0.1:8080", "http://127.0.0.1:1"] {
            let a = flags(|a| {
                a.yes = true;
                a.public_origin = Some(ok.into());
            });
            assert_eq!(plan(&a, &Settings::default(), true, false, false, &mut Script::new(false, &[])).unwrap().settings.public_origin.as_deref(), Some(ok));
        }
        for bad in ["https://127.0.0.1:8080", "http://localhost:8080", "http://example.com", "http://127.0.0.1", "http://127.0.0.1:0", "http://127.0.0.1:x"] {
            let a = flags(|a| {
                a.yes = true;
                a.public_origin = Some(bad.into());
            });
            assert!(plan(&a, &Settings::default(), true, false, false, &mut Script::new(false, &[])).is_err(), "{bad}");
        }
    }

    #[test]
    fn where_there_is_no_service_none_is_installed_or_asked_about() {
        let mut ask = Script::new(true, &["", "", "", ""]);
        let p = plan(&SetupArgs::default(), &Settings::default(), false, false, false, &mut ask).unwrap();
        assert!(!p.service);
        assert!(ask.asked.iter().all(|q| !q.contains("every login")), "{:?}", ask.asked);
        let p = plan(&flags(|a| a.service = true), &Settings::default(), false, false, false, &mut Script::new(true, &["", "", "", ""])).unwrap();
        assert!(!p.service, "--service where there is none installs none");
    }

    #[test]
    fn no_start_means_no_browser_offer_and_no_open_means_none_either() {
        let p = plan(&flags(|a| {
            a.yes = true;
            a.no_start = true;
        }), &Settings::default(), true, false, false, &mut Script::new(true, &[])).unwrap();
        assert!(!p.start && !p.open);
        let p = plan(&flags(|a| {
            a.yes = true;
            a.no_open = true;
        }), &Settings::default(), true, false, false, &mut Script::new(true, &[])).unwrap();
        assert!(p.start && !p.open);
        let both = SetupArgs::try_parse_from_flags(&["--service", "--no-service"]);
        assert!(both.is_err(), "the two flags exclude each other");
    }

    #[test]
    fn a_change_of_secret_store_that_leaves_secrets_behind_needs_a_yes() {
        use SecretStore::{File, Keychain};
        let none = SetupArgs::default();
        let quiet = |from, to, ran, files_hold| check_store_change(&none, from, to, ran, files_hold, &mut Script::new(false, &[]));
        assert!(quiet(File, File, true, true).is_ok(), "no change");
        assert!(quiet(File, Keychain, false, true).is_ok(), "no server has run here");
        assert!(quiet(File, Keychain, true, false).is_ok(), "the file store holds nothing");
        let refused = quiet(File, Keychain, true, true).unwrap_err();
        assert!(refused.contains("Vault's key") && refused.contains("--secret-store file") && refused.contains("--leave-secrets"), "{refused}");
        assert!(quiet(Keychain, File, true, false).is_err(), "a keychain may hold them");

        let scripted = flags(|a| a.yes = true);
        assert!(check_store_change(&scripted, File, Keychain, true, true, &mut Script::new(true, &[])).is_err(), "--yes is not a yes to this");
        assert!(check_store_change(&flags(|a| a.leave_secrets = true), File, Keychain, true, true, &mut Script::new(false, &[])).is_ok());
        assert!(check_store_change(&none, File, Keychain, true, true, &mut Script::new(true, &["y"])).is_ok());
        assert!(check_store_change(&none, File, Keychain, true, true, &mut Script::new(true, &[""])).is_err(), "Enter is no");
    }

    impl SetupArgs {
        fn try_parse_from_flags(args: &[&str]) -> Result<SetupArgs, clap::Error> {
            #[derive(clap::Parser)]
            struct Wrap {
                #[command(flatten)]
                inner: SetupArgs,
            }
            use clap::Parser;
            Wrap::try_parse_from([&["x"], args].concat()).map(|w| w.inner)
        }
    }
}
