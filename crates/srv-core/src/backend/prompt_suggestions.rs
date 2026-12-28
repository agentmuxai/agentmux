// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `--prompt-suggestions` for a Claude Code CLI that documents the flag.
//!
//! The same rules are in `frontend/app/view/agent/prompt-suggestions.ts`.
//! Print or SDK mode is `--output-format stream-json` and `--verbose`, plus
//! `-p`/`--print` or `--input-format stream-json`. The bare flag is the
//! preset (on). An explicit value is left alone by `with_prompt_suggestions`.
//! `for_started_cli` keeps an explicit off on a new enough pin and drops the
//! flag from an older one. A version that is missing, short, or below
//! 2.1.354 does not get the flag.

use crate::backend::obj::{meta_get_string, MetaMapType};

pub const SINCE: &str = "2.1.354";
pub const FLAG: &str = "--prompt-suggestions";
pub const META_CLI_VERSION: &str = "agent:cli_version";

fn version_triple(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn version_at_least(version: &str, floor: &str) -> bool {
    let (Some(got), Some(need)) = (version_triple(version), version_triple(floor)) else {
        return false;
    };
    got >= need
}

fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let prefixed = format!("{name}=");
    for (i, arg) in args.iter().enumerate() {
        if arg == name {
            return args.get(i + 1).map(String::as_str);
        }
        if let Some(value) = arg.strip_prefix(&prefixed) {
            return Some(value);
        }
    }
    None
}

fn flag_present(args: &[String]) -> bool {
    args.iter().any(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}=")))
}

pub fn accepts(args: &[String]) -> bool {
    let verbose = args.iter().any(|arg| arg == "--verbose");
    let format = flag_value(args, "--output-format");
    let input = flag_value(args, "--input-format");
    let print = args.iter().any(|arg| arg == "-p" || arg == "--print");
    verbose && format == Some("stream-json") && (print || input == Some("stream-json"))
}

pub fn with_prompt_suggestions(mut args: Vec<String>, version: Option<&str>) -> Vec<String> {
    if flag_present(&args) || !accepts(&args) || !version.is_some_and(|v| version_at_least(v, SINCE)) {
        return args;
    }
    args.push(FLAG.to_string());
    args
}

/// Add the flag from the version recorded at launch. Never removes one.
pub fn apply_recorded(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let version = meta_get_string(meta, META_CLI_VERSION, "");
    if version.is_empty() {
        return args;
    }
    with_prompt_suggestions(args, Some(&version))
}

fn is_bool_word(word: &str) -> bool {
    matches!(word, "true" | "false" | "1" | "0" | "yes" | "no" | "on" | "off")
}

fn strip_flag(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == FLAG {
            i += 1;
            if i < args.len() && is_bool_word(&args[i]) {
                i += 1;
            }
            continue;
        }
        if args[i].starts_with(&format!("{FLAG}=")) {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

/// `.../cli/claude/<semver>/node_modules/.bin/claude` (either slash). A path
/// with no version segment, such as a channel install that stops at `claude/`,
/// is not a managed pin.
fn managed_pin_version(cmd: &str) -> Option<String> {
    let normalized = cmd.replace('\\', "/");
    let marker = "/cli/claude/";
    let at = normalized.rfind(marker)?;
    let rest = &normalized[at + marker.len()..];
    let mut parts = rest.split('/');
    let version = parts.next()?;
    if parts.next() != Some("node_modules") {
        return None;
    }
    version_triple(version)?;
    Some(version.split(['-', '+']).next().unwrap_or(version).to_string())
}

fn is_off_value(word: &str) -> bool {
    matches!(word.to_ascii_lowercase().as_str(), "false" | "0" | "no" | "off")
}

/// An explicit off (`false`, `0`, `no`, `off`, or `--prompt-suggestions=off`).
/// A bare flag is not off.
fn explicit_off(args: &[String]) -> bool {
    let prefixed = format!("{FLAG}=");
    for (i, arg) in args.iter().enumerate() {
        if arg == FLAG {
            return args.get(i + 1).is_some_and(|next| is_off_value(next));
        }
        if let Some(value) = arg.strip_prefix(&prefixed) {
            return is_off_value(value);
        }
    }
    false
}

/// After the start path replaces a managed pin, that path's version wins:
/// an older pin loses the flag, a new enough pin gains it. An explicit off
/// stays off on a new pin and is removed from an old one, so the pin rewrite
/// cannot turn suggestions back on. Any other path keeps the argv the
/// frontend already chose.
pub fn for_started_cli(cmd: &str, args: Vec<String>) -> Vec<String> {
    let Some(version) = managed_pin_version(cmd) else {
        return args;
    };
    let off = explicit_off(&args);
    let stripped = strip_flag(args);
    if !off {
        return with_prompt_suggestions(stripped, Some(&version));
    }
    if accepts(&stripped) && version_at_least(&version, SINCE) {
        let mut out = stripped;
        out.push(FLAG.to_string());
        out.push("false".to_string());
        return out;
    }
    stripped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print_args() -> Vec<String> {
        ["-p", "--output-format", "stream-json", "--verbose"].into_iter().map(str::to_string).collect()
    }

    #[test]
    fn a_new_enough_print_launch_gains_the_flag_once() {
        let once = with_prompt_suggestions(print_args(), Some("2.1.354"));
        assert_eq!(once.last().map(String::as_str), Some(FLAG));
        assert_eq!(with_prompt_suggestions(once.clone(), Some("2.1.400")), once);
    }

    #[test]
    fn an_older_or_unknown_version_and_an_explicit_off_stay_unchanged() {
        let args = print_args();
        assert_eq!(with_prompt_suggestions(args.clone(), Some("2.1.353")), args);
        assert_eq!(with_prompt_suggestions(args.clone(), Some("latest")), args);
        assert_eq!(with_prompt_suggestions(args.clone(), None), args);
        let mut off = args.clone();
        off.push(FLAG.to_string());
        off.push("false".to_string());
        assert_eq!(with_prompt_suggestions(off.clone(), Some("2.1.354")), off);
    }

    #[test]
    fn a_managed_pin_version_wins_over_the_argv() {
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let mut flagged = print_args();
        flagged.push(FLAG.to_string());
        assert!(!for_started_cli(old, flagged).iter().any(|a| a == FLAG));
        assert!(for_started_cli(new, print_args()).iter().any(|a| a == FLAG));
        let system = r"C:\Program Files\claude\claude.cmd";
        let kept = print_args();
        assert_eq!(for_started_cli(system, kept.clone()), kept);
        let channel = r"C:\Users\u\.agentmux\channels\local-main-x\cli\claude\node_modules\.bin\claude.cmd";
        assert_eq!(for_started_cli(channel, kept.clone()), kept);
    }

    #[test]
    fn an_explicit_off_stays_off_on_a_new_pin_and_is_removed_from_an_old_one() {
        let new = "/data/cli/claude/2.1.354/node_modules/.bin/claude";
        let old = r"C:\data\cli\claude\2.1.353\node_modules\.bin\claude.cmd";
        let mut off = print_args();
        off.push(FLAG.to_string());
        off.push("false".to_string());
        let kept = for_started_cli(new, off.clone());
        assert_eq!(kept[kept.len() - 2], FLAG);
        assert_eq!(kept.last().map(String::as_str), Some("false"));
        assert_eq!(kept.iter().filter(|arg| *arg == FLAG).count(), 1);
        assert!(!for_started_cli(old, off).iter().any(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}="))));
    }
}
