// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { setPlatform } from "@/util/platformutil";
import { SIGN_IN_WAIT_MS, signInThroughThePage, signsInThroughTheAddress, signsInThroughThePage, type PageSignIn } from "./muxbus-page-sign-in";

type Status = { connected: boolean; loginState: string; loginError?: string } | Error;

/** A page whose server says `statuses` one after another, on a clock that only the waits move. */
function page(begun: { url: string; error?: string }, statuses: Status[], opens = true) {
    let clock = 0;
    const seen: { opened: string[]; polls: number } = { opened: [], polls: 0 };
    const steps: PageSignIn = {
        begin: async () => begun,
        status: async () => {
            seen.polls++;
            const next = statuses.shift() ?? { connected: false, loginState: "waiting" };
            if (next instanceof Error) throw next;
            return next;
        },
        open: (url) => {
            seen.opened.push(url);
            return opens;
        },
        sleep: async (ms) => {
            clock += ms;
        },
        now: () => clock,
    };
    return { steps, seen };
}

describe("signInThroughThePage", () => {
    it("opens the page the server named and ends when the server says the account is connected", async () => {
        const { steps, seen } = page({ url: "https://auth.example.test/oauth2/authorize?x=1" }, [
            { connected: false, loginState: "waiting" },
            { connected: true, loginState: "idle" },
        ]);
        const told: [string, boolean][] = [];
        expect(await signInThroughThePage(steps, (url, opened) => told.push([url, opened]))).toEqual({ kind: "signed-in" });
        expect(seen.opened).toEqual(["https://auth.example.test/oauth2/authorize?x=1"]);
        expect(told).toEqual([["https://auth.example.test/oauth2/authorize?x=1", true]]);
        expect(seen.polls).toBe(2);
    });

    it("says so when the browser did not open the page, so the panel can offer the address as a link", async () => {
        const { steps } = page({ url: "https://auth.example.test/a" }, [{ connected: true, loginState: "idle" }], false);
        const told: boolean[] = [];
        await signInThroughThePage(steps, (_url, opened) => told.push(opened));
        expect(told).toEqual([false]);
    });

    it("waits for a host that opens the address itself, and says so when it did not open", async () => {
        const { steps } = page({ url: "https://auth.example.test/a" }, [{ connected: true, loginState: "idle" }]);
        steps.open = async () => false;
        const told: boolean[] = [];
        await signInThroughThePage(steps, (_url, opened) => told.push(opened));
        expect(told).toEqual([false]);
    });

    it("reports a server that could not start it, and opens nothing", async () => {
        const { steps, seen } = page({ url: "", error: "could not reach the login relay" }, []);
        expect(await signInThroughThePage(steps, () => {})).toEqual({ kind: "failed", error: "could not reach the login relay" });
        expect(seen.opened).toEqual([]);
    });

    it("reports the reason the server gives when the sign-in fails", async () => {
        const { steps } = page({ url: "https://auth.example.test/a" }, [{ connected: false, loginState: "failed", loginError: "Cognito returned error: access_denied" }]);
        expect(await signInThroughThePage(steps, () => {})).toEqual({ kind: "failed", error: "Cognito returned error: access_denied" });
    });

    it("takes an idle server that is not connected for a cancel, not a failure", async () => {
        const { steps } = page({ url: "https://auth.example.test/a" }, [{ connected: false, loginState: "idle" }]);
        expect(await signInThroughThePage(steps, () => {})).toEqual({ kind: "cancelled" });
    });

    it("looks again when the server cannot be reached for a moment", async () => {
        const { steps, seen } = page({ url: "https://auth.example.test/a" }, [new Error("socket closed"), { connected: true, loginState: "idle" }]);
        expect(await signInThroughThePage(steps, () => {})).toEqual({ kind: "signed-in" });
        expect(seen.polls).toBe(2);
    });

    it("stops waiting when the server's own limit has passed", async () => {
        const { steps } = page({ url: "https://auth.example.test/a" }, []);
        expect(await signInThroughThePage(steps, () => {})).toEqual({ kind: "timeout" });
        expect(SIGN_IN_WAIT_MS).toBeGreaterThan(5 * 60_000);
    });
});

describe("signsInThroughThePage", () => {
    it("is a browser signed in to a Headless server, the one that has a session of its own to end", () => {
        const w = window as unknown as { api?: unknown };
        expect(signsInThroughThePage()).toBe(false);
        w.api = {};
        expect(signsInThroughThePage()).toBe(false);
        w.api = { signOutThisBrowser: async () => {} };
        expect(signsInThroughThePage()).toBe(true);
        delete w.api;
    });
});

describe("signsInThroughTheAddress", () => {
    it("is a Headless server's page, and a Linux desktop, whose own open cannot say how it ended", () => {
        try {
            setPlatform("darwin");
            expect(signsInThroughTheAddress()).toBe(false);
            setPlatform("win32");
            expect(signsInThroughTheAddress()).toBe(false);
            setPlatform("linux");
            expect(signsInThroughTheAddress()).toBe(true);
        } finally {
            setPlatform("darwin");
        }
    });
});
