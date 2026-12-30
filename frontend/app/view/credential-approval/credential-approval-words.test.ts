// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { approvalWords, plainText } from "./credential-approval-words";

const asked = { origin: "https://staging.example.com", realm: "Staging realm", isProxy: false, maskedUsername: "al***", firstUse: false };

describe("the credential approval window's words", () => {
    it("asks as before for a login that already names the prompt's realm", () => {
        const w = approvalWords(asked);
        expect(w).toMatchObject({ title: "Use saved sign-in?", allow: "Approve", deny: "Deny", note: "" });
        expect(w.siteLine).toBe("https://staging.example.com says: Staging realm");
        expect(w.body).toContain("al***");
    });

    it("says a first use is the browser's own sign-in box for the realm on the site, not the page", () => {
        const w = approvalWords({ ...asked, firstUse: true });
        expect(w.body).toContain("browser's own sign-in box");
        expect(w.body).toContain("realm “Staging realm” on https://staging.example.com");
        expect(w.body).toContain("not part of the page");
        expect(w.body).toContain("al***");
        expect(w.note).toContain("remembers the realm");
    });

    it("offers Allow once and Deny for a first use, and never Always", () => {
        const w = approvalWords({ ...asked, firstUse: true });
        expect([w.allow, w.deny]).toEqual(["Allow once", "Deny"]);
        expect(JSON.stringify(w)).not.toMatch(/always/i);
    });

    it("says when the site is one of the login's other sites, and promises to remember nothing", () => {
        const w = approvalWords({ ...asked, firstUse: true, extraSite: true });
        expect(w.body).toContain("browser's own sign-in box");
        expect(w.body).toContain("lists this site");
        expect(w.body).toContain("al***");
        expect(w.note).toContain("asked each time");
        expect(w.note).not.toContain("remembers");
        expect([w.allow, w.deny]).toEqual(["Allow once", "Deny"]);
    });

    it("names the site the sign-in is saved for, cleaned and cut like the other words", () => {
        const at = { ...asked, firstUse: true, extraSite: true };
        const body = approvalWords({ ...at, savedSite: "https://sso.example.com" }).body;
        expect(body).toContain("the sign-in you saved for https://sso.example.com: al***");
        expect(body).toContain("lists this site as one of its other sites");
        const long = `https://${"a".repeat(60)}.${"b".repeat(60)}.example.co.uk:8443`;
        const cut = approvalWords({ ...at, savedSite: long }).body;
        expect(cut).toContain(".example.co.uk:8443");
        expect(cut).not.toContain(long);
        expect(approvalWords({ ...at, savedSite: "https://sso\u202E.example.com" }).body).toContain("https://sso.example.com:");
        // Nothing to name: the text that only says the site is listed.
        for (const savedSite of ["", "\u200B"]) {
            const without = approvalWords({ ...at, savedSite }).body;
            expect(without).toContain("A saved sign-in lists this site among its other sites");
            expect(without).not.toContain("saved for");
        }
    });

    it("keeps a proxy's prompt as it was, even if a first use were claimed for it", () => {
        const w = approvalWords({ ...asked, isProxy: true, firstUse: true });
        expect(w.title).toBe("Use saved proxy credential?");
        expect(w.allow).toBe("Approve");
    });

    it("shows a hostile realm as one plain bounded line that cannot reorder the sentence", () => {
        const hostile = `Admin\u202Egnp.exe\u200B\u2066${"x".repeat(300)}\u2028`;
        for (const firstUse of [true, false]) {
            const w = approvalWords({ ...asked, realm: hostile, firstUse });
            expect(w.realm).not.toMatch(/[\u202E\u200B\u2066\u2028]/);
            expect(Array.from(w.realm).length).toBeLessThanOrEqual(80);
            expect(w.body).not.toMatch(/[\u202E\u200B\u2066\u2028]/);
            expect(Array.from(w.body).length).toBeLessThan(500);
        }
        expect(approvalWords({ ...asked, firstUse: true }).body).toContain("realm “Staging realm” on https://staging.example.com");
    });

    it("shortens a long site name in the middle and keeps the host's last labels and port", () => {
        const origin = `https://sign-in.${"very-long-name.".repeat(8)}example.co.uk:8443`;
        for (const firstUse of [true, false]) {
            const w = approvalWords({ ...asked, origin, firstUse });
            expect(w.origin.startsWith("https://sign-in.")).toBe(true);
            expect(w.origin.endsWith(".example.co.uk:8443")).toBe(true);
            expect(w.origin).toContain("…");
            expect(Array.from(w.origin).length).toBeLessThanOrEqual(80);
            expect(w.siteLine).toContain(w.origin);
        }
        expect(approvalWords({ ...asked, origin, firstUse: true }).body).toContain(".example.co.uk:8443");
    });

    it("shows the last three labels whole even when they are longer than the usual bound", () => {
        const ending = `${"a".repeat(60)}.${"b".repeat(40)}.example`;
        const w = approvalWords({ ...asked, origin: `https://${"sub.".repeat(20)}${ending}` });
        expect(w.origin.endsWith(`…${ending}`)).toBe(true);
    });

    it("takes control and format characters out and counts characters, not code units", () => {
        expect(plainText("a\u0007b\nc\u202Ed\u200Be\uFEFFf\u00ADg")).toBe("abcdefg");
        expect(plainText("😀".repeat(200), 80)).toBe("😀".repeat(80));
        expect(plainText("")).toBe("");
    });

    it("reads without a realm or a user name", () => {
        const w = approvalWords({ origin: "", realm: "", isProxy: false, maskedUsername: "", firstUse: true });
        expect(w.body).toContain("this site");
        expect(w.siteLine).toBe("This site");
        expect(w.body).toContain("this account");
    });
});
