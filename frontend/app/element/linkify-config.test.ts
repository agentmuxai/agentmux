// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { isLikelyFilename, isSafeHref, linkify, normalizeHref } from "./linkify-config";

describe("linkify-config", () => {
    describe("normalizeHref", () => {
        it("returns explicit schema URLs unchanged", () => {
            expect(normalizeHref("http:", "http://example.com")).toBe("http://example.com");
            expect(normalizeHref("https:", "https://example.com/path")).toBe("https://example.com/path");
            expect(normalizeHref("mailto:", "mailto:user@example.com")).toBe("mailto:user@example.com");
            expect(normalizeHref("ssh:", "ssh://git@github.com")).toBe("ssh://git@github.com");
        });

        it("upgrades bare public domains from http to https", () => {
            expect(normalizeHref("", "http://github.com")).toBe("https://github.com");
            expect(normalizeHref("", "http://example.com/foo?bar=1")).toBe("https://example.com/foo?bar=1");
            expect(normalizeHref("", "http://sub.domain.org:8080/path")).toBe("https://sub.domain.org:8080/path");
        });

        it("keeps local and private-network addresses on http", () => {
            expect(normalizeHref("", "http://localhost")).toBe("http://localhost");
            expect(normalizeHref("", "http://localhost:3000")).toBe("http://localhost:3000");
            expect(normalizeHref("", "http://127.0.0.1")).toBe("http://127.0.0.1");
            expect(normalizeHref("", "http://127.0.0.1:8080/api")).toBe("http://127.0.0.1:8080/api");
            expect(normalizeHref("", "http://0.0.0.0:4000")).toBe("http://0.0.0.0:4000");
            expect(normalizeHref("", "http://10.0.0.1")).toBe("http://10.0.0.1");
            for (const n of [16, 24, 31]) {
                expect(normalizeHref("", `http://172.${n}.0.1:5000`)).toBe(`http://172.${n}.0.1:5000`);
            }
            expect(normalizeHref("", "http://192.168.0.1:80")).toBe("http://192.168.0.1:80");
        });

        it("upgrades addresses outside private ranges to https", () => {
            for (const n of [15, 32]) {
                expect(normalizeHref("", `http://172.${n}.0.1:5000`)).toBe(`https://172.${n}.0.1:5000`);
            }
            expect(normalizeHref("", "http://192.169.1.1")).toBe("https://192.169.1.1");
            expect(normalizeHref("", "http://11.0.0.1")).toBe("https://11.0.0.1");
        });
    });

    describe("isLikelyFilename", () => {
        it("rejects explicit schema matches as real URLs", () => {
            expect(isLikelyFilename("https:", "https://main.rs")).toBe(false);
            expect(isLikelyFilename("http:", "http://setup.py")).toBe(false);
        });

        it("detects generic stems with source code extensions as filenames", () => {
            expect(isLikelyFilename("", "http://main.rs")).toBe(true);
            expect(isLikelyFilename("", "http://setup.py")).toBe(true);
            expect(isLikelyFilename("", "http://build.sh")).toBe(true);
            expect(isLikelyFilename("", "http://index.py/path")).toBe(true);
            expect(isLikelyFilename("", "http://config.rs:8080")).toBe(true);
        });

        it("detects all-uppercase labels with source code extensions as filenames", () => {
            expect(isLikelyFilename("", "http://README.md")).toBe(true);
            expect(isLikelyFilename("", "http://CHANGELOG.md")).toBe(true);
            expect(isLikelyFilename("", "http://LICENSE.md")).toBe(true);
            expect(isLikelyFilename("", "http://SETUP.PY")).toBe(true);
        });

        it("keeps real single-label domains and common TLDs as URLs", () => {
            expect(isLikelyFilename("", "http://docs.rs")).toBe(false);
            expect(isLikelyFilename("", "http://pkg.sh")).toBe(false);
            expect(isLikelyFilename("", "http://rustup.rs")).toBe(false);
            expect(isLikelyFilename("", "http://example.com")).toBe(false);
            expect(isLikelyFilename("", "http://main.com")).toBe(false);
        });

        it("does not flag multi-dot hosts or single-char labels as filenames", () => {
            expect(isLikelyFilename("", "http://api.docs.rs")).toBe(false);
            expect(isLikelyFilename("", "http://a.md")).toBe(false);
            expect(isLikelyFilename("", "http://A.README.md")).toBe(false);
            expect(isLikelyFilename("", "http://A.md")).toBe(false);
        });
    });

    describe("isSafeHref", () => {
        it("accepts allowed schemes in any case", () => {
            expect(isSafeHref("http://example.com")).toBe(true);
            expect(isSafeHref("https://example.com")).toBe(true);
            expect(isSafeHref("HTTPS://EXAMPLE.COM")).toBe(true);
            expect(isSafeHref("ftp://files.example.com")).toBe(true);
            expect(isSafeHref("mailto:user@example.com")).toBe(true);
            expect(isSafeHref("ssh://git@github.com")).toBe(true);
            expect(isSafeHref("ssh:host.local")).toBe(true);
            expect(isSafeHref("file:///C:/path/file.txt")).toBe(true);
            expect(isSafeHref("agentmux://settings/recording")).toBe(true);
            expect(isSafeHref("//cdn.example.com/asset.js")).toBe(true);
        });

        it("rejects unsafe or unlisted schemes", () => {
            expect(isSafeHref("javascript:alert(1)")).toBe(false);
            expect(isSafeHref("data:text/html,test")).toBe(false);
            expect(isSafeHref("vbscript:msgbox(1)")).toBe(false);
            expect(isSafeHref("blob:https://example.com/1234")).toBe(false);
            expect(isSafeHref("unknown://test")).toBe(false);
        });
    });

    describe("agentmux: custom rule in linkify", () => {
        it("matches bare agentmux: deep links to places", () => {
            const matches = linkify.match("see agentmux://settings/recording for options");
            expect(matches).not.toBeNull();
            expect(matches?.[0].url).toBe("agentmux://settings/recording");
        });

        it("strips trailing sentence punctuation from place links", () => {
            const matches = linkify.match("open agentmux://settings/recording.");
            expect(matches).not.toBeNull();
            expect(matches?.[0].url).toBe("agentmux://settings/recording");
            expect(matches?.[0].raw).toBe("agentmux://settings/recording");
        });

        it("does not bare-link task links or unrecognised agentmux URLs", () => {
            const taskMatches = linkify.match("check agentmux://task/123");
            expect(taskMatches).toBeNull();

            const unknownMatches = linkify.match("visit agentmux://unknown/place");
            expect(unknownMatches).toBeNull();
        });
    });
});
