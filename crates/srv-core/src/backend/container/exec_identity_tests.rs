// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::parse_id_output;

#[test]
fn parses_the_ordinary_two_line_form() {
    assert_eq!(parse_id_output("1000\n1000\n"), Some((1000, 1000)));
}

#[test]
fn parses_root_and_a_split_uid_gid() {
    assert_eq!(parse_id_output("0\n0\n"), Some((0, 0)));
    assert_eq!(parse_id_output("1000\n2000\n"), Some((1000, 2000)));
}

/// Docker multiplexes frames, so the two numbers may arrive however they
/// arrive — whitespace splitting must not care.
#[test]
fn tolerates_arbitrary_whitespace_and_framing() {
    assert_eq!(parse_id_output("  1000 \r\n  1000  \r\n"), Some((1000, 1000)));
    assert_eq!(parse_id_output("1000 1000"), Some((1000, 1000)));
}

/// The whole point of returning Option: a failed or truncated probe must
/// NOT silently become root (reagent P1, PR #2883).
#[test]
fn a_missing_or_malformed_probe_is_none_not_root() {
    assert_eq!(parse_id_output(""), None);
    assert_eq!(parse_id_output("1000"), None, "gid missing");
    assert_eq!(parse_id_output("id: command not found"), None);
    assert_eq!(parse_id_output("uid=1000(agent)"), None, "not the -u form");
    assert_eq!(parse_id_output("-1\n-1\n"), None, "negative is not a uid");
}
