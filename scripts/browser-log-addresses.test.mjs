// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The logs hold no page address beyond scheme and host, and no page title. This reads the browser code of the host, srv and the
// window, and fails on a logging call that takes an address or a title as it is. Wrap an address in the helper of its side
// (Rust `address_for_log` / `log_address`, TypeScript `logAddress`), and log no title.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = fileURLToPath(new URL("..", import.meta.url));

/** A name that holds a page's address or title. */
const RAW =
    /\b(?!url_only\b)\w*(url|title|href|favicon)\w*\b|\b(addressBar|origins?|origin_dbg|page|site|realm|realm_str|realm_dbg|popup_host|host_str|host_dbg)\b/i;

/** Calls that turn an address into what may be logged, and counts of things: their arguments are not looked at. */
const SAFE_CALLS = ["address_for_log(", "log_address(", "logAddress(", "logText(", "origin_for_log("];

function files(dir, want) {
    const out = [];
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) out.push(...files(path, want));
        else if (want(name)) out.push(path);
    }
    return out;
}

/** The text between the parenthesis at `open` and the one that closes it. */
function enclosed(src, open) {
    let depth = 1;
    let quote = "";
    let i = open + 1;
    for (; i < src.length && depth; i++) {
        const c = src[i];
        if (quote) {
            if (c === "\\") i++;
            else if (c === quote) quote = "";
        } else if (c === '"' || c === "`") quote = c;
        else if (c === "/" && src[i + 1] === "/") i = src.indexOf("\n", i);
        else if (c === "(") depth++;
        else if (c === ")") depth--;
    }
    return src.slice(open + 1, i - 1);
}

/** `body` without the arguments of a safe call. */
function withoutSafe(body) {
    let out = body;
    for (const call of SAFE_CALLS) {
        for (let at = out.indexOf(call); at >= 0; at = out.indexOf(call)) {
            const inner = enclosed(out, at + call.length - 1);
            out = out.slice(0, at) + "safe" + out.slice(at + call.length + inner.length + 1);
        }
    }
    return out;
}

/** The values a call formats: a Rust string keeps its `{named}` captures, a TypeScript one its `${...}` expressions. */
function values(body, rust) {
    const text = rust
        ? body.replace(/"(?:\\.|[^"\\])*"/g, (s) => (s.match(/\{[A-Za-z_]\w*/g) ?? []).join(" "))
        : body
              .replace(/`(?:\\.|[^`\\])*`/g, (s) => (s.match(/\$\{[^}]*\}/g) ?? []).join(" "))
              .replace(/"(?:\\.|[^"\\\n])*"/g, "");
    return text
        .replace(/\/\/.*$/gm, "")
        // A field's name says nothing of what it holds.
        .replace(/\b\w+\s*=\s*[%?]?(?:\w+::)*safe\b/g, "safe")
        .replace(/\.origin\.[xy]\b/g, "")
        // A length or a count of one is not the thing itself.
        .replace(/\b[\w.?]*(url|title|origins?)\w*(\?)?\.(length|len\(\)|chars\(\)\.count\(\))/gi, "count");
}

function offenders(paths, call, rust) {
    const found = [];
    for (const path of paths) {
        let src = readFileSync(path, "utf8").replace(/\r\n/g, "\n");
        if (rust) src = src.split("#[cfg(test)]\nmod ")[0];
        for (const m of src.matchAll(call)) {
            const at = m.index + m[0].length - 1;
            const taken = values(withoutSafe(enclosed(src, at)), rust);
            if (RAW.test(taken)) found.push(`${relative(ROOT, path).replaceAll("\\", "/")}:${src.slice(0, m.index).split("\n").length}`);
        }
    }
    return found;
}

describe("page addresses and titles stay out of the logs", () => {
    it("in the host and srv", () => {
        const rust = (name) => name.endsWith(".rs") && !name.includes("tests");
        const paths = [
            ...["browser_pane", "browser_panes", "client", "browser_api", "wrr"].flatMap((d) => files(join(ROOT, "crates/cef/src", d), rust)),
            ...files(join(ROOT, "crates/srv/src/server"), (name) => rust(name) && /^(browser|ui_)/.test(name)),
        ];
        expect(offenders(paths, /(?:tracing::(?:info|warn|error|debug|trace)!|pane_trace)\(/g, true)).toEqual([]);
    });

    it("in the window", () => {
        const paths = [
            ...files(join(ROOT, "frontend/app/view/browser"), (name) => /\.tsx?$/.test(name) && !/\.test\./.test(name)),
            // The pane header draws a browser pane's icon, and logs it.
            join(ROOT, "frontend/app/block/blockframe.tsx"),
        ];
        expect(offenders(paths, /(?<!function |private )\b(?:console\.(?:log|warn|error|info|debug)|Logger\.\w+|diag|this\.diag)\(/g, false)).toEqual([]);
    });
});
