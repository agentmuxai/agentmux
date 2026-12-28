// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the composer's next-prompt ghost text is built from: the person's own requests, and nothing else.
//!
//! The suggestion used to be predicted from the pane's whole recent conversation. In it, a jekt from another
//! agent, a schedule or CLI note and the assistant's own messages all read as "what is being worked on", so
//! the ghost text offered things the person never asked about ("verify that release X is published", from a
//! line an agent wrote hours earlier). Now the model sees only:
//!
//! - the person's last request, in their words: what is being worked on;
//! - the pane's running one-line goal (`term:ambient_summary`, kept by the session-title call, which already
//!   moves on when the person moves to a new request);
//! - up to [`EARLIER_KEPT`] earlier requests, one clipped line each, as background.
//!
//! Never the assistant's messages, tool results, jekts, broadcasts from other senders or system notes. When
//! the person has no request in the pane, there is nothing to build on and nothing is shown: an empty
//! composer is better than a wrong suggestion.

use super::prompt::clip_material;

/// How the previous suggestion ended, as the pane reports it, counted beside the call outcomes
/// (`outcome::record_feedback`). Taken with Tab (or Right Arrow).
pub const FEEDBACK_TAKEN: &str = "tab_taken";
/// A new request was sent without taking the suggestion that was on screen.
pub const FEEDBACK_DISMISSED: &str = "dismissed";

/// The count label for what the pane reported (`tab` or `dismissed`); `None` for anything else.
pub fn feedback_label(reported: &str) -> Option<&'static str> {
    match reported {
        "tab" => Some(FEEDBACK_TAKEN),
        "dismissed" => Some(FEEDBACK_DISMISSED),
        _ => None,
    }
}

/// Earlier requests shown beside the last one.
pub const EARLIER_KEPT: usize = 3;
/// The last request is shown whole up to this many characters; a longer one keeps its start and its end.
const LAST_HEAD_CHARS: usize = 400;
const LAST_TAIL_CHARS: usize = 200;
/// An earlier request is shown as one line of at most this many characters.
const EARLIER_LINE_CHARS: usize = 110;

/// Markers srv puts at the start of a message, by sender. Only `USER` and a `BROADCAST` the person typed are
/// the person's own words; every other sender's marker means the text is not.
const SENDER_MARKERS: &[&str] = &["JEKT", "JEKT-QUOTED", "BROADCAST", "BROADCAST-QUOTED", "USER", "KANBAN", "BULLETIN", "SUPERVISOR"];

/// The person's request in a pane message, or `None` when the message is not theirs: another agent's jekt, a
/// Kanban or Supervisor turn, a bulletin, an AgentMux note, a CLI notice, or nothing. The header srv puts on
/// the person's own message (`[USER:FROM=user …]`, a broadcast they typed) is removed and the body kept.
pub fn person_text(message: &str) -> Option<String> {
    let text = message.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(marker) = leading_marker(text) {
        let name = marker.split(':').next().unwrap_or("");
        let typed_by_person = name == "USER" || (name == "BROADCAST" && marker.contains("FROM=user"));
        if !typed_by_person {
            return None;
        }
        let (_, body) = text.split_once('\n')?;
        let body = body.trim();
        return if body.is_empty() { None } else { Some(body.to_string()) };
    }
    if text.starts_with("[AgentMux]") || text.starts_with("<system-reminder") || text.starts_with("<task-notification") {
        return None;
    }
    Some(text.to_string())
}

/// The inside of a leading `[NAME:…]` marker whose NAME is a known sender marker.
fn leading_marker(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('[')?;
    let inner = &rest[..rest.find(']')?];
    let name = inner.split(':').next()?;
    if inner.contains(':') && SENDER_MARKERS.contains(&name) {
        Some(inner)
    } else {
        None
    }
}

/// One line: whitespace collapsed, cut to `max` characters with an ellipsis.
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// The person's requests a suggestion is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requests {
    /// The latest request, clipped to a length the prompt can carry.
    pub last: String,
    /// Up to [`EARLIER_KEPT`] requests before it, oldest first, one clipped line each.
    pub earlier: Vec<String>,
    /// Every word the person wrote in these requests, whole, for [`is_grounded`].
    all: String,
}

impl Requests {
    /// From the person's messages, oldest first. A message that is not theirs is left out (`person_text`),
    /// so a list that holds none gives `None`.
    pub fn from_texts(messages: &[String]) -> Option<Requests> {
        let mut mine: Vec<String> = messages.iter().filter_map(|m| person_text(m)).collect();
        let last = mine.pop()?;
        let skip = mine.len().saturating_sub(EARLIER_KEPT);
        let earlier: Vec<String> = mine.iter().skip(skip).map(|m| one_line(m, EARLIER_LINE_CHARS)).collect();
        let mut all = mine.join("\n");
        all.push('\n');
        all.push_str(&last);
        Some(Requests { last: clip_material(&last, LAST_HEAD_CHARS, LAST_TAIL_CHARS), earlier, all })
    }

    /// From a digest (`[user] …`, `[assistant] …`, `[tool] …`, `[error] …` entries, a message's own lines
    /// following its tag): the `[user]` entries that are the person's. Used when the pane sent no list of
    /// their messages, the block's output file being the source.
    pub fn from_digest(digest: &str) -> Option<Requests> {
        let mut entries: Vec<(bool, String)> = Vec::new();
        for line in digest.lines() {
            if let Some(text) = line.strip_prefix("[user] ") {
                entries.push((true, text.to_string()));
            } else if ["[assistant] ", "[tool] ", "[error] "].iter().any(|tag| line.starts_with(tag)) {
                entries.push((false, String::new()));
            } else if let Some((true, text)) = entries.last_mut() {
                text.push('\n');
                text.push_str(line);
            }
        }
        let messages: Vec<String> = entries.into_iter().filter(|(user, _)| *user).map(|(_, text)| text).collect();
        Requests::from_texts(&messages)
    }
}

/// Words that, by themselves, do not say what the work is. A short "yes" is the
/// same as "continue": nothing is suggested from it. A word that is only digits
/// counts the same way.
const APPROVAL_WORDS: &[&str] = &[
    "yes", "y", "yeah", "yep", "yup", "ok", "okay", "k", "continue", "go", "ahead", "on", "looks", "look", "good",
    "sounds", "sound", "do", "it", "that", "please", "thanks", "thank", "you", "lgtm", "sure", "fine", "to", "me",
    "proceed", "for", "green", "light", "great", "all", "hi", "hello", "hey",
];
const APPROVAL_MAX_WORDS: usize = 6;

fn is_approval_word(word: &str) -> bool {
    word.chars().all(|c| c.is_ascii_digit())
        || APPROVAL_WORDS.iter().any(|known| word.eq_ignore_ascii_case(known))
}

/// Whether the current request says what is being worked on. A greeting, a nudge,
/// or a short approval does not, so no suggestion is built from it.
pub fn shows_the_work(request: &str) -> bool {
    let words: Vec<&str> = request.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    if words.is_empty() || words.len() > APPROVAL_MAX_WORDS {
        return !words.is_empty();
    }
    !words.iter().all(|word| is_approval_word(word))
}

/// Whether a suggestion stays within what the person has said. A token with a digit in it (a version, a
/// PR or task number, a hash, a count) must appear in their requests or the goal line: such a token in a
/// suggestion came from somewhere else, which is how a stale line from an agent ended up in the composer.
pub fn is_grounded(suggestion: &str, requests: &Requests, goal: Option<&str>) -> bool {
    let known = format!("{}\n{}", requests.all, goal.unwrap_or("")).to_lowercase();
    suggestion.split_whitespace().all(|word| {
        let token = word.trim_matches(|c: char| !c.is_alphanumeric());
        !token.chars().any(|c| c.is_ascii_digit()) || known.contains(&token.to_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_persons_own_words_are_kept() {
        assert_eq!(person_text("  fix the login bug \n"), Some("fix the login bug".into()));
        assert_eq!(person_text("[TODO: this is mine] then fix it"), Some("[TODO: this is mine] then fix it".into()));
    }

    #[test]
    fn another_senders_message_is_not_the_persons() {
        for message in [
            "[JEKT:FROM=agenty TO=agent1 TIER=coord TRUST=host-verified]\nVerify that release 0.60.68 is published",
            "[BROADCAST:FROM=agenty VIA=swarm TO=a]\nhello",
            "[KANBAN:FROM=agenty BY=agent]\ntask started",
            "[BULLETIN:FROM=agenty]\nquota is tight",
            "[SUPERVISOR:mode=steady]\nkeep going",
            "[AgentMux] AgentMux was upgraded from 0.60.66 to 0.60.68",
            "<system-reminder>\nmemory\n</system-reminder>",
            "<task-notification>\ndone\n</task-notification>",
            "   ",
        ] {
            assert_eq!(person_text(message), None, "{message}");
        }
    }

    #[test]
    fn the_header_srv_puts_on_the_persons_message_is_removed() {
        assert_eq!(person_text("[USER:FROM=user TS=1796863984]\nrefine the ghost text"), Some("refine the ghost text".into()));
        assert_eq!(
            person_text("[BROADCAST:FROM=user VIA=swarm TO=a RECIPIENTS=3]\nupgrade the fleet"),
            Some("upgrade the fleet".into())
        );
        assert_eq!(person_text("[USER:FROM=user TS=1]"), None);
    }

    #[test]
    fn the_last_request_is_the_current_one_and_earlier_ones_are_one_clipped_line_each() {
        let long = format!("first line of an early request\n{}", "x".repeat(300));
        let r = Requests::from_texts(&texts(&["a", long.as_str(), "c", "d", "fix the ghost text"])).unwrap();
        assert_eq!(r.last, "fix the ghost text");
        assert_eq!(r.earlier.len(), EARLIER_KEPT);
        assert_eq!(r.earlier[2], "d");
        assert!(r.earlier[0].starts_with("first line of an early request x"), "{:?}", r.earlier);
        assert!(r.earlier[0].chars().count() <= 110, "{:?}", r.earlier);
        assert!(!r.earlier[0].contains('\n'));
    }

    #[test]
    fn a_long_last_request_keeps_its_start_and_its_end() {
        let message = format!("{}{}{}", "a".repeat(500), "b".repeat(500), "c".repeat(100));
        let r = Requests::from_texts(&[message]).unwrap();
        assert!(r.last.starts_with(&"a".repeat(400)) && r.last.ends_with(&"c".repeat(100)), "{}", r.last);
    }

    #[test]
    fn with_none_of_the_persons_requests_there_is_nothing_to_build_on() {
        assert_eq!(Requests::from_texts(&[]), None);
        assert_eq!(Requests::from_texts(&texts(&["[JEKT:FROM=x TO=y]\nverify the release"])), None);
    }

    #[test]
    fn a_digest_yields_only_the_persons_user_entries_never_the_assistants() {
        let digest = "[user] refine the ghost text\n[assistant] Verify that release 0.60.68 is published.\n[tool] Read\n\
                      [user] [JEKT:FROM=agenty TO=agent1]\nmore from an agent\n[user] and make it cheap\nwith one model call\n[assistant] Done.";
        let r = Requests::from_digest(digest).unwrap();
        assert_eq!(r.last, "and make it cheap\nwith one model call");
        assert_eq!(r.earlier, vec!["refine the ghost text".to_string()]);
        assert!(!r.last.contains("release") && !r.earlier.concat().contains("release"));
        assert_eq!(Requests::from_digest("[assistant] hello\n[tool] Read"), None);
    }

    #[test]
    fn a_short_approval_does_not_show_the_work_and_a_real_request_does() {
        for request in ["yes", "Yes!", "yes, looks good", "yes looks good to me", "ok go", "OK.", "continue", "go on", "thanks"] {
            assert!(!shows_the_work(request), "{request}");
        }
        for request in ["fix the login bug", "show me the release notes", "yes, publish the notes", "look at the tests"] {
            assert!(shows_the_work(request), "{request}");
        }
    }

    #[test]
    fn proceed_green_light_and_a_bare_number_do_not_show_the_work() {
        for request in ["yes proceed", "proceed do it", "go for it", "green light", "yes to 1,2,3", "yes great", "all good", "hi", "hello", "hey"] {
            assert!(!shows_the_work(request), "{request}");
        }
        for request in [
            "proceed with the login fix",
            "green light the merge",
            "great, fix the login",
            "fix all the login bugs",
            "fix bug 12",
            "hello, fix the login",
        ] {
            assert!(shows_the_work(request), "{request}");
        }
    }

    #[test]
    fn a_suggestion_with_a_number_the_person_never_wrote_is_not_grounded() {
        let r = Requests::from_texts(&texts(&["fix the ghost text in the composer"])).unwrap();
        assert!(is_grounded("Add a test for the ghost text", &r, None));
        assert!(!is_grounded("Verify that release 0.60.68 is published", &r, None));
        assert!(!is_grounded("Merge #9734 once it is green", &r, None));
        let r = Requests::from_texts(&texts(&["merge #9734 and check 0.60.68"])).unwrap();
        assert!(is_grounded("Verify release 0.60.68.", &r, None));
        assert!(is_grounded("Merge #9734", &r, None));
        // The goal line counts as the person's context too.
        let r = Requests::from_texts(&texts(&["carry on"])).unwrap();
        assert!(is_grounded("Finish task 49805", &r, Some("Refine ghost text, task 49805")));
        assert!(!is_grounded("Finish task 49805", &r, None));
    }

    #[test]
    fn the_pane_reports_two_endings() {
        assert_eq!(feedback_label("tab"), Some(FEEDBACK_TAKEN));
        assert_eq!(feedback_label("dismissed"), Some(FEEDBACK_DISMISSED));
        assert_eq!(feedback_label("shown"), None);
        assert_eq!(feedback_label(""), None);
    }
}
