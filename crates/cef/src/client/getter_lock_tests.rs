// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The functions that hand CEF a handler never take the handler's lock.
//!
//! CEF calls them whenever it needs one, also in the middle of a call that a callback makes while it holds
//! that lock: `on_load_end` shows and focuses a popup window, and focusing it asks for the focus handler on
//! the same thread. A getter that waits for the lock there waits for itself, and the app stops.

/// Every `fn …_handler(…)` of `handlers.rs`, by name, with its body and without its comments.
fn getters() -> Vec<(String, String)> {
    let source = include_str!("handlers.rs").replace("\r\n", "\n");
    let mut found = Vec::new();
    for part in source.split("\n        fn ").skip(1) {
        let name = part.split('(').next().unwrap_or_default();
        if !name.ends_with("_handler") {
            continue;
        }
        let body = part.split("\n        }\n").next().unwrap_or_default();
        let code: Vec<&str> = body
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        found.push((name.to_string(), code.join("\n")));
    }
    found
}

#[test]
fn no_handler_getter_takes_a_lock() {
    let getters = getters();
    for name in [
        "focus_handler",
        "find_handler",
        "download_handler",
        "dialog_handler",
        "jsdialog_handler",
        "permission_handler",
        "resource_request_handler",
    ] {
        assert!(
            getters.iter().any(|(found, _)| found == name),
            "{name} is not where this test looks for it"
        );
    }
    for (name, code) in getters {
        assert!(
            !code.contains("lock("),
            "{name} takes a lock CEF's caller may already hold on this thread:\n{code}"
        );
    }
}
