// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for scripts/lib/server-kind-checks.mjs (the `server-kind` ratchet of check-import-ratchets.mjs).

import { describe, expect, it } from "vitest";
import { ALLOWED, ALLOWED_SITES, rustHits, serverKindHits, tsHits } from "./lib/server-kind-checks.mjs";

describe("rustHits", () => {
    it("counts a feature that asks whether srv is headless", () => {
        const src = `fn f() { if crate::headless::active() { a(); } if headless::active() { b(); } }`;
        expect(rustHits(src)).toEqual({ "headless-flag": 2 });
        expect(rustHits(`fn f() { crate::backend::startup_mode::headless() }`)).toEqual({ "startup-mode": 1 });
    });

    it("counts the launch argument or variable read by a feature", () => {
        expect(rustHits(`fn f(a: &[String]) -> bool { a.iter().any(|x| x == "--headless") }`)).toEqual({ "headless-argument": 1 });
        expect(rustHits(`fn f() -> bool { std::env::var("AGENTMUX_HEADLESS").is_ok() }`)).toEqual({ "headless-env": 1 });
        // Building a start line is not asking.
        expect(rustHits(`fn f() -> Vec<&'static str> { vec!["agentmux-srv", "--headless"] }`)).toEqual({});
    });

    it("counts a channel compared with a name", () => {
        expect(rustHits(`fn f(channel: &str) -> bool { channel == "stable" }`)).toEqual({ "channel-name": 1 });
        expect(rustHits(`fn f() -> bool { "headless" != local_channel_id() }`)).toEqual({ "channel-name": 1 });
        expect(rustHits(`fn f(channel: &str) -> bool { channel.starts_with("local-") }`)).toEqual({ "channel-name": 1 });
        // An identity used as a value is not a check.
        expect(rustHits(`fn f() -> String { format!("channels/{}", local_channel_id()) }`)).toEqual({});
    });

    it("skips comments, strings that only mention it, and test items", () => {
        expect(rustHits(`// if headless::active() {}\n/* startup_mode::headless() */\nfn f() {}`)).toEqual({});
        expect(rustHits(`fn f() { log("headless::active() is gone"); }`)).toEqual({});
        expect(rustHits(`// x == "--headless"\nfn f() {}`)).toEqual({});
        const withTests = `fn f() {}\n#[cfg(test)]\nmod tests {\n  fn t() { assert!(a == "--headless"); assert!(headless::active()); }\n}\n`;
        expect(rustHits(withTests)).toEqual({});
    });
});

describe("tsHits", () => {
    it("counts the install label read to choose a behavior", () => {
        expect(tsHits(`if (status?.install === "headless-user") { go(); }`)).toEqual({ "install-label": 1 });
        expect(tsHits(`const h = install.startsWith("headless");`)).toEqual({ "install-label": 1 });
        expect(tsHits(`// install === "headless"\nconst x = 1;`)).toEqual({});
        expect(tsHits(`const label = "version";`)).toEqual({});
    });
});

describe("serverKindHits", () => {
    it("is keyed by path and rule, and leaves out the files that decide the kind", () => {
        const rust = new Map([
            ["crates/srv/src/a.rs", `fn f() { if headless::active() {} }`],
            ["crates/srv/src/headless.rs", `pub fn active() -> bool { true } fn g() { if headless::active() {} }`],
        ]);
        const ts = new Map([["frontend/app/x.ts", `if (install === "headless-user") {}`]]);
        const hits = serverKindHits(rust, ts);
        expect([...hits]).toEqual([
            ["crates/srv/src/a.rs::headless-flag", 1],
            ["frontend/app/x.ts::install-label", 1],
        ]);
        expect(ALLOWED.has("crates/common/src/server_kind.rs")).toBe(true);
    });

    it("does not count a site that names the channel on purpose, and says why", () => {
        const site = "crates/launcher/src/second_instance.rs";
        const src = `fn f(channel: &str) -> bool { channel.starts_with("dev-") }`;
        expect(ALLOWED_SITES.get(`${site}::channel-name`)).toMatch(/\S/);
        expect([...serverKindHits(new Map([[site, src]]), new Map())]).toEqual([]);
        // The same check anywhere else is counted.
        expect([...serverKindHits(new Map([["crates/srv/src/other.rs", src]]), new Map())]).toEqual([["crates/srv/src/other.rs::channel-name", 1]]);
    });
});
