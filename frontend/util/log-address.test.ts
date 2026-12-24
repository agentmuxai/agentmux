// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { logAddress, logText } from "./log-address";

const INCOGNITO = "incognito:0f0e2d1c-aaaa-bbbb";

describe("what a log may hold of an address", () => {
    it("is its scheme, host and port only", () => {
        expect(logAddress("https://example.com/reset/abc?code=s3cret")).toBe("https://example.com");
        expect(logAddress("https://example.com/callback#access_token=s3cret")).toBe("https://example.com");
        expect(logAddress("https://someone:s3cret@example.com:8443/a")).toBe("https://example.com:8443");
        expect(logAddress("data:text/html,s3cret")).toBe("data:");
        expect(logAddress("blob:https://example.com/s3cret")).toBe("blob:");
    });

    it("gives back nothing of text that is not an address", () => {
        for (const typed of ["how to reset s3cret", "s3cret:pass", "example.com/s3cret"]) {
            expect(logAddress(typed)).toBe("(not an address)");
        }
        expect(logAddress("")).toBe("");
        expect(logAddress(undefined)).toBe("");
    });

    it("names nothing of an Incognito tab's address", () => {
        expect(logAddress("https://example.com/a?code=s3cret", INCOGNITO)).toBe("incognito");
    });

    it("keeps only an error code of a message about an Incognito tab, which can name a host on its own", () => {
        expect(logText("could not load https://example.com/a?code=s3cret", INCOGNITO)).toBe("(incognito)");
        expect(logText("example.com: net::ERR_NAME_NOT_RESOLVED", INCOGNITO)).toBe("(incognito) net::ERR_NAME_NOT_RESOLVED");
        expect(logText("ERR_ABORTED loading example.com", INCOGNITO)).toBe("(incognito) ERR_ABORTED");
    });

    it("cuts down each address inside a message", () => {
        expect(logText("could not load https://example.com/a?code=s3cret: timed out")).toBe("could not load https://example.com timed out");
        expect(logText(null)).toBe("");
    });
});
