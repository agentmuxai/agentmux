// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The scan on text that leaves this computer for an assistant's vendor (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md).
//!
//! What a leader answers an assistant, and the brief an assistant reads, go to the vendor under the vendor's terms. A leader
//! that was fed hostile text could put private material in an answer, so every such text is checked here first, for every
//! vendor, and a hit **refuses the send**. The refusal names the kinds of hit and never the text, so a refusal does not
//! repeat what it stopped.
//!
//! The scan is shape-based and best effort: it errs toward refusing, and a refusal costs the leader one rewording. It is not
//! a promise that nothing private is left in a text.

use agentmux_common::redact::redact_secrets_at_word_starts;

const SECRET: &str = "a secret or token";
const EMAIL: &str = "an email address";
const IP: &str = "an IP address";
const HOST: &str = "an internal host name";
const AWS: &str = "an AWS account id or ARN";
const PATH: &str = "a path on this computer";

/// Name endings that mean a host on a private network.
const INTERNAL_SUFFIXES: [&str; 7] = [".local", ".internal", ".lan", ".corp", ".home", ".localdomain", ".intranet"];

/// The kinds of private text in `text`, each once and in a fixed order; empty when it is clean.
pub(super) fn find(text: &str, hostname: &str) -> Vec<&'static str> {
    find_with(text, &own_host_names(hostname))
}

/// `Ok` when `text` may leave for a vendor, or the refusal to give whoever wrote it.
pub(super) fn screen(text: &str, hostname: &str) -> Result<(), String> {
    let kinds = find(text, hostname);
    if kinds.is_empty() {
        Ok(())
    } else {
        Err(refusal(&kinds))
    }
}

/// What the writer is told: the kinds, never the text.
fn refusal(kinds: &[&str]) -> String {
    format!(
        "the text holds {}. What goes to an assistant goes to its vendor, so it may hold no secret, address, host, account id or path of this computer. Say it in other words (\"a host\", \"the repository\") and try again.",
        kinds.join(", ")
    )
}

/// This computer's own name, which a text must not give away: the OS hostname srv reports (its short form too) and, where a
/// shell set them, the usual environment variables.
fn own_host_names(hostname: &str) -> Vec<String> {
    let from_env = ["COMPUTERNAME", "HOSTNAME"].iter().filter_map(|key| std::env::var(key).ok());
    let mut names: Vec<String> = Vec::new();
    for full in std::iter::once(hostname.to_string()).chain(from_env) {
        let full = full.trim().to_ascii_lowercase();
        let short = full.split('.').next().unwrap_or("").to_string();
        for name in [full, short] {
            if name.len() >= 3 && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn find_with(text: &str, own_hosts: &[String]) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    if redact_secrets_at_word_starts(text) != text {
        kinds.push(SECRET);
    }
    if has_email(text) {
        kinds.push(EMAIL);
    }
    if has_ip(text) {
        kinds.push(IP);
    }
    if has_internal_host(text, own_hosts) {
        kinds.push(HOST);
    }
    if has_aws(text) {
        kinds.push(AWS);
    }
    if has_local_path(text) {
        kinds.push(PATH);
    }
    kinds
}

fn has_email(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices('@').any(|(at, _)| {
        let local = at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || b"._%+-".contains(&bytes[at - 1]));
        let rest = &text[at + 1..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')).unwrap_or(rest.len());
        let domain = rest[..end].trim_matches('.');
        let top = domain.rsplit('.').next().unwrap_or("");
        local && domain.contains('.') && top.len() >= 2 && top.chars().all(|c| c.is_ascii_alphabetic())
    })
}

fn has_ip(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).any(is_ipv4)
        || text.split(|c: char| !(c.is_ascii_alphanumeric() || c == ':')).any(is_ipv6)
}

fn is_ipv4(token: &str) -> bool {
    let parts: Vec<&str> = token.trim_matches('.').split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

/// An address written with colons: a token of hex digits and colons, with `::` or all eight groups. A path such as
/// `std::fmt::Display` is not one: its letters are not all hex digits, and a time such as `10:30:15` has neither.
fn is_ipv6(token: &str) -> bool {
    let colons = token.matches(':').count();
    colons >= 2
        && token.chars().all(|c| c.is_ascii_hexdigit() || c == ':')
        && token.chars().any(|c| c.is_ascii_hexdigit())
        && token.split(':').all(|group| group.len() <= 4)
        && (token.contains("::") || colons == 7)
}

fn has_internal_host(text: &str, own_hosts: &[String]) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')).any(|word| {
        let word = word.trim_matches('.');
        word == "localhost"
            || INTERNAL_SUFFIXES.iter().any(|suffix| word.len() > suffix.len() && word.ends_with(suffix))
            || own_hosts.iter().any(|host| word == host)
    })
}

fn has_aws(text: &str) -> bool {
    if text.contains("arn:aws") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    let names_an_account = lower.contains("account") || lower.contains("aws");
    names_an_account && text.split(|c: char| !c.is_ascii_digit()).any(|digits| digits.len() == 12)
}

fn has_local_path(text: &str) -> bool {
    // The person's AgentMux folder, not the public name `agentmux.ai`.
    let lower = text.to_ascii_lowercase();
    if lower.contains(".agentmux/") || lower.contains(".agentmux\\") {
        return true;
    }
    let bytes = text.as_bytes();
    // A drive path: `C:\...` or `C:/...`, but not the `p://` of `http://`.
    for i in 1..bytes.len().saturating_sub(2) {
        let slash = bytes[i + 1] == b'\\' || bytes[i + 1] == b'/';
        if bytes[i] == b':' && slash && bytes[i - 1].is_ascii_alphabetic() && (i < 2 || !bytes[i - 2].is_ascii_alphanumeric()) {
            return true;
        }
    }
    // A home folder: `/Users/name` or `/home/name` at the start of a path, not inside a URL's path.
    ["/Users/", "/home/"].iter().any(|marker| {
        text.match_indices(marker).any(|(at, _)| {
            let before_ok = match text[..at].chars().next_back() {
                None => true,
                Some(c) => !(c.is_ascii_alphanumeric() || "._-/%~".contains(c)),
            };
            let after_ok = text[at + marker.len()..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
            before_ok && after_ok
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<&'static str> {
        find_with(text, &["narko".to_string()])
    }

    #[test]
    fn a_clean_answer_passes() {
        for clean in [
            "The review is done and the PR is merged. It takes 3.5 seconds; see https://github.com/agentmuxai/agentmux/pull/10387.",
            "Use std::fmt::Display here, at 10:30:15, with Rust 1.2.3 and the page https://example.com/home/page and /api/users/42.",
            "Branch it as claude-duet/fix-typo and run the tests next to what you changed.",
            "mail to the maintainers through the repository's contributing file, not here@",
            "The docs are at docs.agentmux.ai and the changelog is on agentmux.ai/blog.",
        ] {
            assert!(kinds(clean).is_empty(), "{clean}: {:?}", kinds(clean));
        }
    }

    #[test]
    fn screen_refuses_a_hit_and_names_only_its_kind() {
        let why = screen("use ghp_abcdefghijklmnop1234567890 for it", "").unwrap_err();
        assert!(why.starts_with("the text holds a secret or token."), "{why}");
        assert!(!why.contains("ghp_"), "{why}");
    }

    #[test]
    fn each_kind_is_found() {
        assert_eq!(kinds("use ghp_abcdefghijklmnop1234567890 for it"), vec![SECRET]);
        // Built in pieces so no whole key block or ARN sits in the source.
        let key_block = format!("{dashes}BEGIN PRIVATE KEY{dashes}\nabc\n{dashes}END PRIVATE KEY{dashes}", dashes = "-----");
        assert_eq!(kinds(&key_block), vec![SECRET]);
        assert_eq!(kinds("write to jo.smith@example.com today"), vec![EMAIL]);
        assert_eq!(kinds("the box at 10.0.0.12 is up"), vec![IP]);
        assert_eq!(kinds("on fe80::1ff:fe23:4567:890a or ::1"), vec![IP]);
        assert_eq!(kinds("reach build-box.local first"), vec![HOST]);
        assert_eq!(kinds("it listens on localhost"), vec![HOST]);
        assert_eq!(kinds("it ran on Narko last night"), vec![HOST], "this computer's own name");
        assert_eq!(kinds(&format!("role {}:aws:iam::{}:root", "arn", "123456789012")), vec![AWS]);
        assert_eq!(kinds("the account is 123456789012"), vec![AWS]);
        assert_eq!(kinds("see C:\\Users\\jo\\work and D:/data"), vec![PATH]);
        assert_eq!(kinds("see /Users/jo/work"), vec![PATH]);
        assert_eq!(kinds("see (/home/jo/work)"), vec![PATH]);
        assert_eq!(kinds("under .agentmux/agents"), vec![PATH]);
    }

    #[test]
    fn this_computers_name_is_refused_from_the_os_hostname_and_its_short_form() {
        assert!(screen("it ran on Narko.lan.example last night", "narko.lan.example").is_err());
        assert!(screen("it ran on narko last night", "Narko.local").is_err(), "the short form of a dotted hostname");
        assert!(screen("it ran on a build machine last night", "narko").is_ok());
        assert_eq!(own_host_names("  ").iter().filter(|n| n.is_empty()).count(), 0, "no empty name is ever a match");
    }

    #[test]
    fn a_twelve_digit_number_alone_is_not_an_account() {
        assert!(kinds("the build took 123456789012 nanoseconds").is_empty());
    }

    #[test]
    fn several_kinds_are_named_once_in_order_and_the_refusal_never_repeats_the_text() {
        let text = "mail jo@example.com the key ghp_abcdefghijklmnop1234567890 at 10.0.0.12";
        assert_eq!(kinds(text), vec![SECRET, EMAIL, IP]);
        let why = refusal(&kinds(text));
        assert!(why.contains("a secret or token, an email address, an IP address"), "{why}");
        assert!(!why.contains("jo@example") && !why.contains("ghp_") && !why.contains("10.0.0"), "{why}");
    }
}
