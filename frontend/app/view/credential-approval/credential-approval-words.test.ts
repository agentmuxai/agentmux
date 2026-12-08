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
