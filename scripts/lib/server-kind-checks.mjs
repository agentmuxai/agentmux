// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The rules of the `server-kind` ratchet in check-import-ratchets.mjs: a feature asks the server capability table
// (`agentmux_common::server_kind::caps`, docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md section 5), never
// whether srv is headless, which channel it runs in or which install it is. This finds the places that still do.
//
// A hit is counted per `<path>::<rule>`. The baseline holds today's hits and may only shrink; the migration (the spec's
// section 6) moves each one to a capability lookup, and the last PR deletes the baseline file so any new hit fails.
//
// Read without a parser, like the other ratchets: Rust production code only (test files, `#[cfg(test)]` items skipped);
// TypeScript outside tests. A pattern that names a string is matched on the source, with the comment lines taken out, and
// counted only when the code before it is production code.

import { blankCfgTest, maskRust, rustCode } from "./source-mask.mjs";

/** Files that decide the kind or describe it: they may name what the rules look for. */
export const ALLOWED = new Set([
    "crates/common/src/server_kind.rs",
    "crates/srv/src/headless.rs",
    "crates/srv-core/src/backend/startup_mode.rs",
    // The build kind (stable, dev, a local build) is its own axis, derived from the channel's name on purpose.
    "crates/common/src/build_kind.rs",
]);

/**
 * Sites that compare the channel with a name on purpose, each with its reason: the channel's name says where the data lives
 * and whether this is a `task dev` or local build (the build axis, `build_kind.rs`), not which kind of server this is. They
 * are not counted. Key: `<path>::<rule>`.
 */
export const ALLOWED_SITES = new Map([
    ["crates/launcher/src/second_instance.rs::channel-name", "a `dev-` channel is a `task dev` build: its own instance, never joined to a release's"],
    ["crates/srv-core/src/adoption.rs::channel-name", "a `local-` channel is a local package build: which build's data folder a copy is adopted from"],
    ["crates/srv-core/src/backend/update/check.rs::channel-name", "a `dev-` channel runs from source and never upgrades itself: a fact of the build"],
    ["crates/srv-core/src/muxbus/wan_presence/policy.rs::channel-name", "a `dev-` channel does not publish presence by default: a fact of the build"],
    ["crates/srv/src/agentmux_cli/reach.rs::channel-name", "a `dev-` channel does not reach out by default: a fact of the build"],
]);

/** Rules matched on Rust code with comments, strings and test items blanked. */
const RUST_CODE_RULES = [
    { rule: "headless-flag", re: /\bheadless::active\s*\(/g },
    { rule: "startup-mode", re: /\bstartup_mode::headless\s*\(/g },
];

/** Rules that name a string, matched on the source. */
const RUST_STRING_RULES = [
    // The launch arguments or variable read by a feature instead of the kind.
    { rule: "headless-argument", re: /(?:[!=]=\s*"--headless"|"--headless"\s*[!=]=)/g },
    { rule: "headless-env", re: /\b(?:var|var_os)\(\s*"AGENTMUX_HEADLESS"\s*\)/g },
    // The channel is an identity (a data folder, a registry name): comparing it with a literal picks a behavior by name.
    { rule: "channel-name", re: /\b\w*channel\w*(?:\(\))?\s*[!=]=\s*"[A-Za-z-]+"|"[A-Za-z-]+"\s*[!=]=\s*\w*channel\w*(?:\(\))?|\bchannel\w*\.starts_with\(\s*"(?:local|dev|stable|headless)/gi },
];

/** Rules on frontend source: the install's label, read to choose a behavior. */
const TS_RULES = [
    { rule: "install-label", re: /\binstall\w*\s*[!=]==?\s*["']headless|\.startsWith\(\s*["']headless|["']headless-(?:user|service|other)["']|["']container["']\s*[!=]==?\s*\w*install/g },
];

const count = (text, re) => (text.match(re) ?? []).length;

/** Source with line and block comments blanked, strings kept, offsets unchanged. */
function withoutComments(src) {
    const blank = (m) => m.replace(/[^\n]/g, " ");
    return src.replace(/\/\*[\s\S]*?\*\//g, blank).replace(/(^|[^:"'\\])\/\/[^\n]*/g, (m, lead) => lead + blank(m.slice(lead.length)));
}

/** Whether the code just before offset `at` of `src` is production code (not inside a `#[cfg(test)]` item). */
function inProduction(masked, tests, at) {
    for (let k = at - 1; k >= 0; k--) {
        if (masked[k] !== " " && masked[k] !== "\n" && masked[k] !== "\t" && masked[k] !== "\r") return tests[k] !== " ";
    }
    return true;
}

/** `{ rule: count }` for one Rust source file's production code. */
export function rustHits(src) {
    const out = {};
    const code = rustCode(src);
    for (const { rule, re } of RUST_CODE_RULES) {
        const n = count(code, re);
        if (n) out[rule] = n;
    }
    const masked = maskRust(src);
    const tests = blankCfgTest(masked);
    const text = withoutComments(src);
    for (const { rule, re } of RUST_STRING_RULES) {
        let n = 0;
        for (const m of text.matchAll(re)) if (inProduction(masked, tests, m.index)) n++;
        if (n) out[rule] = n;
    }
    return out;
}

/** `{ rule: count }` for one TypeScript source file. */
export function tsHits(src) {
    const out = {};
    const text = withoutComments(src);
    for (const { rule, re } of TS_RULES) {
        const n = count(text, re);
        if (n) out[rule] = n;
    }
    return out;
}

/** `Map<"<path>::<rule>", count>` over `{ path -> text }` Maps of Rust production files and frontend files. */
export function serverKindHits(rustSources, tsSources) {
    const out = new Map();
    const add = (path, hits) => {
        if (ALLOWED.has(path)) return;
        for (const [rule, n] of Object.entries(hits)) if (!ALLOWED_SITES.has(`${path}::${rule}`)) out.set(`${path}::${rule}`, n);
    };
    for (const [path, src] of rustSources) add(path, rustHits(src));
    for (const [path, src] of tsSources) add(path, tsHits(src));
    return out;
}
