// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `agentmux status` says of the browsers open on a server that serves its own UI: how many, one line per live session
//! (its label, when it was signed in, when it was last used and when it ends), and how each recent confirm of a browser
//! arrived (from a process outside every agent's process tree, from one that could not be found, or refused because it came
//! from inside an agent's tree). A line holds no code, cookie or token: a session is named by eight hex characters of its
//! cookie's digest, which reaches nothing.

use crate::client::run_client;
use crate::status::human_duration;
use crate::DataPaths;

/// The answer of `agentmux-srv sessions`.
pub struct Browsers {
    pub count: u64,
    /// The live sessions, as the server listed them: most recently used first.
    pub live: Vec<Live>,
    /// `<unix ms> <session's check phrase> <how>`, oldest first.
    pub confirms: Vec<String>,
}

/// One live browser session: the label `agentmux sessions --end` takes, and when it was signed in, last used and ends.
pub struct Live {
    pub id: String,
    pub confirmed_unix: u64,
    pub last_used_unix: u64,
    pub ends_unix: u64,
}

impl Browsers {
    /// When the first of the live sessions ends, so `status` can say how long the sign-ins have.
    pub fn next_end_unix(&self) -> Option<u64> {
        self.live.iter().map(|l| l.ends_unix).min()
    }
}

/// How many browsers are open now, which sessions they are and how the recent confirms arrived, asked of the running server;
/// None when it cannot say (the server does not serve its own UI, or does not answer).
pub fn asked(paths: &DataPaths) -> Option<Browsers> {
    let (code, out) = run_client(paths, "sessions", &[], true);
    if code != 0 {
        return None;
    }
    parse(&out)
}

/// `sessions`: the browsers signed in to this server, or with `end` the one session that label names, signed out. What the
/// server prints is what the person reads; nothing here parses it.
pub fn sessions(paths: &DataPaths, end: Option<&str>) -> i32 {
    let extra: Vec<String> = end.map(|label| vec!["--end".to_string(), label.to_string()]).unwrap_or_default();
    run_client(paths, "sessions", &extra, false).0
}

/// The number on the first line, then a `live <label> <confirmed unix> <last used unix> <ends unix>` line for each live
/// session, then a `confirm <unix ms> <phrase> <how>` line for each confirm.
pub fn parse(out: &str) -> Option<Browsers> {
    let mut lines = out.lines();
    let count = lines.next()?.trim().parse().ok()?;
    let mut live = Vec::new();
    let mut confirms = Vec::new();
    for line in lines.map(str::trim) {
        if let Some(rest) = line.strip_prefix("live ") {
            let mut parts = rest.split_whitespace();
            let (Some(id), Some(confirmed), Some(last_used), Some(ends)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let (Some(confirmed), Some(last_used), Some(ends)) =
                (confirmed.parse::<u64>().ok(), last_used.parse::<u64>().ok(), ends.parse::<u64>().ok())
            else {
                continue;
            };
            live.push(Live { id: id.to_string(), confirmed_unix: confirmed, last_used_unix: last_used, ends_unix: ends });
        } else if let Some(entry) = line.strip_prefix("confirm ") {
            confirms.push(entry.to_string());
        }
    }
    Some(Browsers { count, live, confirms })
}

/// What `status` says of the browsers open: how many, when the next one ends, and how to see or end them.
pub fn line(b: &Browsers) -> String {
    match b.count {
        0 => "none open (`agentmux open` opens one)".to_string(),
        n => {
            let ends = b
                .next_end_unix()
                .map(|ends| format!(", the next ends in {}", human_duration(ends.saturating_sub(agentmux_common::time::now_secs_u64()))))
                .unwrap_or_default();
            format!("{n} open{ends} (`agentmux sessions` lists them; `agentmux logout` ends them all)")
        }
    }
}

/// The lines of one confirm, as `status` prints it.
pub fn confirm_line(entry: &str) -> String {
    let mut parts = entry.splitn(3, ' ');
    let (at, session, how) = (parts.next().unwrap_or(""), parts.next().unwrap_or("?"), parts.next().unwrap_or("?"));
    let when = at.parse::<u64>().ok().map(|ms| agentmux_common::time::now_secs_u64().saturating_sub(ms / 1000));
    let ago = when.map_or_else(|| "at an unknown time".to_string(), |s| format!("{} ago", human_duration(s)));
    format!("    browser {session}: confirmed {ago}, {how}")
}

/// One live session, as `status` prints it: the label, and how long it has been signed in, how recently it was used and when
/// it ends.
pub fn live_line(entry: &Live, now: u64) -> String {
    format!(
        "    browser {}: signed in {} ago, last used {} ago, ends in {}",
        entry.id,
        human_duration(now.saturating_sub(entry.confirmed_unix)),
        human_duration(now.saturating_sub(entry.last_used_unix)),
        human_duration(entry.ends_unix.saturating_sub(now))
    )
}

pub fn print(b: &Browsers) {
    println!("  browsers: {}", line(b));
    let now = agentmux_common::time::now_secs_u64();
    for entry in &b.live {
        println!("{}", live_line(entry, now));
    }
    for entry in &b.confirms {
        println!("{}", confirm_line(entry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed() -> Browsers {
        let out = "2\nlive 3f9a1c2b 1700000000 1700000900 1700043200\nlive 8c2d4e5f 1699900000 1700001000 1700015400\nconfirm 1700000000000 kela-mivo peer outside agent trees\nconfirm 1700000005000 sano-teri refused: agent:opaz\n";
        parse(out).unwrap()
    }

    #[test]
    fn the_number_then_each_live_session_then_each_confirm() {
        let b = parsed();
        assert_eq!(b.count, 2);
        assert_eq!(b.live.len(), 2);
        assert_eq!(
            (b.live[0].id.as_str(), b.live[0].confirmed_unix, b.live[0].last_used_unix, b.live[0].ends_unix),
            ("3f9a1c2b", 1700000000, 1700000900, 1700043200)
        );
        assert_eq!(b.next_end_unix(), Some(1700015400), "the first of them to end");
        assert_eq!(b.confirms, ["1700000000000 kela-mivo peer outside agent trees", "1700000005000 sano-teri refused: agent:opaz"]);
        assert!(confirm_line(&b.confirms[1]).contains("sano-teri") && confirm_line(&b.confirms[1]).ends_with("refused: agent:opaz"));
    }

    #[test]
    fn a_server_that_lists_no_confirms_still_gives_the_number() {
        assert_eq!(parse("0\n").unwrap().count, 0);
        assert!(parse("0\n").unwrap().confirms.is_empty());
        assert!(parse("0\n").unwrap().live.is_empty());
        assert!(parse("not a number").is_none());
        // A line that is not one of the two known kinds is left out, not read as anything.
        let b = parse("1\nlive\nnonsense\n").unwrap();
        assert_eq!((b.count, b.live.len(), b.confirms.len()), (1, 0, 0));
    }

    #[test]
    fn the_browsers_line_says_none_or_how_many_and_how_to_see_and_end_them() {
        assert!(line(&Browsers { count: 0, live: Vec::new(), confirms: Vec::new() }).contains("none"));
        assert!(line(&Browsers { count: 0, live: Vec::new(), confirms: Vec::new() }).contains("agentmux open"));
        let one = line(&Browsers {
            count: 1,
            live: vec![Live { id: "3f9a1c2b".into(), confirmed_unix: 0, last_used_unix: 0, ends_unix: 0 }],
            confirms: Vec::new(),
        });
        assert!(one.starts_with("1 open"), "{one}");
        assert!(one.contains("agentmux sessions") && one.contains("agentmux logout"), "{one}");
        let many = line(&Browsers {
            count: 3,
            live: vec![Live { id: "3f9a1c2b".into(), confirmed_unix: 0, last_used_unix: 0, ends_unix: 0 }],
            confirms: Vec::new(),
        });
        assert!(many.starts_with("3 open"), "{many}");
    }

    #[test]
    fn the_sessions_command_lists_or_ends_the_one_label_it_is_given() {
        use clap::Parser;
        let parse = |args: &[&str]| crate::Cli::try_parse_from([&["agentmux"], args].concat()).unwrap().command;
        assert!(matches!(parse(&["sessions"]), crate::Cmd::Sessions { end: None }));
        assert!(matches!(
            parse(&["sessions", "--end", "3f9a1c2b"]),
            crate::Cmd::Sessions { end: Some(label) } if label == "3f9a1c2b"
        ));
    }

    #[test]
    fn a_live_line_names_the_session_and_says_when_it_ends() {
        let entry = Live { id: "3f9a1c2b".into(), confirmed_unix: 1000, last_used_unix: 1000, ends_unix: 1000 + 11 * 3600 };
        let said = live_line(&entry, 1000 + 3600);
        assert!(said.contains("3f9a1c2b"), "{said}");
        // `human_duration` counts minutes up to 90, so an hour of it is "60m".
        assert!(said.contains("signed in 60m ago") && said.contains("last used 60m ago"), "{said}");
        assert!(said.contains("ends in 10h"), "{said}");
        // Past 90 minutes it counts hours.
        let later = live_line(&entry, 1000 + 5400);
        assert!(later.contains("signed in 1h ago") && later.contains("last used 1h ago"), "{later}");
        assert!(later.contains("ends in 9h"), "{later}");
    }
}
