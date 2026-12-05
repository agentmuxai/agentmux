// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { approvalWords } from "./credential-approval-words";

const asked = { origin: "https://staging.example.com", realm: "Staging realm", isProxy: false, maskedUsername: "al***", firstUse: false };

describe("the credential approval window's words", () => {
    it("asks as before for a login that already names the prompt's realm", () => {
        const w = approvalWords(asked);
        expect(w).toMatchObject({ title: "Use saved sign-in?", allow: "Approve", deny: "Deny", note: "" });
        expect(w.body).toContain("al***");
    });

    it("says a first use is the browser's own sign-in box for the realm on the site, not the page", () => {
        const w = approvalWords({ ...asked, firstUse: true });
        expect(w.body).toContain("browser's own sign-in box");
        expect(w.body).toContain("realm “Staging realm” on https://staging.example.com");
        expect(w.body).toContain("not part of the page");
        expect(w.body).toContain("al***");
        expect(w.note).toContain("remembers this realm");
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

    it("reads without a realm or a user name", () => {
        const w = approvalWords({ origin: "", realm: "", isProxy: false, maskedUsername: "", firstUse: true });
        expect(w.body).toContain("this site");
        expect(w.body).toContain("this account");
    });
});
