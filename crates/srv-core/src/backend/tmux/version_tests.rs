// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Version`: what `tmux -V` prints, and the two floors of §3.3.

use super::version::{Version, CONTROL_MIN, FALLBACK_MIN};

#[test]
fn reads_the_versions_tmux_prints() {
    let version = Version::parse("tmux 3.4\n").expect("3.4");
    assert_eq!(
        (version.major, version.minor, version.patch, version.suffix),
        (3, 4, 0, None)
    );
    assert_eq!(version.to_string(), "3.4");
    assert!(version.at_least(3, 2));
    assert!(version.supports_control_mode());

    // The suffix does not matter to a floor: 3.2a meets 3.2.
    let version = Version::parse("tmux 3.2a").expect("3.2a");
    assert_eq!(version.to_string(), "3.2a");
    assert!(version.supports_control_mode());
    assert!(!version.at_least(3, 3));

    let version = Version::parse("tmux 2.1").expect("2.1");
    assert_eq!(version.to_string(), "2.1");
    assert!(version.supports_fallback());
    assert!(!version.supports_control_mode());

    // A release candidate of a tmux that is not out yet prints `next-`.
    assert_eq!(
        Version::parse("tmux next-3.5"),
        Some(Version {
            major: 3,
            minor: 5,
            patch: 0,
            suffix: None,
        })
    );
    let version = Version::parse("tmux 3.5a.1").expect("3.5a.1");
    assert_eq!(version.to_string(), "3.5a.1");
    assert_eq!(version.patch, 1);
}

#[test]
fn rejects_text_that_is_not_a_tmux_version() {
    for text in [
        "3.4",
        "tmux",
        "tmux x.1",
        "tmux 3",
        "tmux 3.4 extra",
        "tmux 3..4",
        "tmux 3.4\nsecond line",
        "",
    ] {
        assert!(Version::parse(text).is_none(), "{text:?} should not parse");
    }
}

#[test]
fn the_floors_are_the_specs() {
    assert_eq!(FALLBACK_MIN, (2, 1));
    assert_eq!(CONTROL_MIN, (3, 2));
    // Ubuntu 20.04's 3.0a: the fallback works and control mode does not, which is what §3.3
    // tells the person.
    let old = Version::parse("tmux 3.0a").unwrap();
    assert!(old.supports_fallback());
    assert!(!old.supports_control_mode());
    // 2.0 predates the fallback floor.
    let older = Version::parse("tmux 2.0").unwrap();
    assert!(!older.supports_fallback());
}
