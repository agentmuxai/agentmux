// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Notices: what is left of a finding after what the person did (dismissed subjects, a snooze, what they were told), the snooze
// choices, and the Vault review's finding.

import type { NoticeStateRow } from "@/types/rpc/NoticeStateRow";
import { describe, expect, it } from "vitest";
import { cloudSignInFinding, museSandboxFinding, reviewSubjects, runChecks, snoozeArgs, vaultReviewFinding, visibleNotices, type Finding, type VaultReview } from "./notice-checks";

const NOW = 1_000_000_000;
const DAY = 24 * 60 * 60 * 1000;

const finding = (over: Partial<Finding> = {}): Finding => ({
    key: "vault-review",
    subjects: ["a", "b", "c"],
    severity: "info",
    titleKey: "t",
    messageKey: "m",
    params: { parts: "x" },
    action: { kind: "open-vault", section: "review" },
    snooze: ["1d", "1w", "version"],
    ...over,
});

const state = (over: Partial<NoticeStateRow> = {}): NoticeStateRow => ({
    key: "vault-review",
    told: [],
    dismissed: [],
    snooze_until_ms: 0,
    snooze_version: "",
    ...over,
});

describe("visibleNotices", () => {
    it("shows a finding nobody has acted on, every subject new, with its count", () => {
        const [n] = visibleNotices([finding()], [], NOW, "1.0");
        expect(n.visible).toEqual(["a", "b", "c"]);
        expect(n.fresh).toEqual(["a", "b", "c"]);
        expect(n.params.count).toBe(3);
        expect(n.params.parts).toBe("x");
    });

    it("never raises a dismissed subject again, and counts only the others", () => {
        const [n] = visibleNotices([finding()], [state({ dismissed: ["a", "b"], told: ["a", "b"] })], NOW, "1.0");
        expect(n.visible).toEqual(["c"]);
        expect(n.fresh).toEqual(["c"]);
        expect(n.params.count).toBe(1);
    });

    it("has nothing to say once every subject is dismissed, and a subject that is new raises it again", () => {
        expect(visibleNotices([finding()], [state({ dismissed: ["a", "b", "c"] })], NOW, "1.0")).toEqual([]);
        const [n] = visibleNotices([finding({ subjects: ["a", "b", "c", "d"] })], [state({ dismissed: ["a", "b", "c"], told: ["a", "b", "c"] })], NOW, "1.0");
        expect(n.visible).toEqual(["d"]);
    });

    it("is not new for a subject the person was told about", () => {
        const [n] = visibleNotices([finding()], [state({ told: ["a", "b", "c"] })], NOW, "1.0");
        expect(n.visible).toHaveLength(3);
        expect(n.fresh).toEqual([]);
    });

    it("hides a snoozed notice until its time, and while the app is still the snoozed version", () => {
        expect(visibleNotices([finding()], [state({ snooze_until_ms: NOW + 1 })], NOW, "1.0")).toEqual([]);
        expect(visibleNotices([finding()], [state({ snooze_until_ms: NOW })], NOW, "1.0")).toHaveLength(1);
        expect(visibleNotices([finding()], [state({ snooze_version: "1.0" })], NOW, "1.0")).toEqual([]);
        expect(visibleNotices([finding()], [state({ snooze_version: "1.0" })], NOW, "1.1")).toHaveLength(1);
        expect(visibleNotices([finding()], [state({ snooze_version: "1.0" })], NOW, "")).toHaveLength(1);
    });

    it("keeps the kinds apart and counts a repeated subject once", () => {
        const list = visibleNotices([finding({ subjects: ["a", "a"] }), finding({ key: "other" })], [state({ dismissed: ["a"] })], NOW, "1.0");
        expect(list.map((n) => n.key)).toEqual(["other"]);
        expect(visibleNotices([finding({ subjects: ["a", "a", "b"] })], [], NOW, "1.0")[0].params.count).toBe(2);
    });
});

describe("snoozeArgs", () => {
    it("is a day, a week or the version the app is now", () => {
        expect(snoozeArgs("1d", NOW, "1.0")).toEqual({ until_ms: NOW + DAY });
        expect(snoozeArgs("1w", NOW, "1.0")).toEqual({ until_ms: NOW + 7 * DAY });
        expect(snoozeArgs("version", NOW, "1.0")).toEqual({ version: "1.0" });
    });
});

const group = (ids: string[]) => ({ count: ids.length, entries: ids.map((id) => ({ id, label: id })) });
const review = (over: Partial<VaultReview> = {}): VaultReview => ({
    expired: group([]),
    refused: group([]),
    no_site: group([]),
    unused: group([]),
    never_used: group([]),
    proposals: group([]),
    duplicates: { count: 0, groups: [] },
    agent_changes: { count: 0, seqs: [] },
    ...over,
});

describe("the Vault review", () => {
    it("says nothing when the Vault has nothing to review", () => {
        expect(vaultReviewFinding(review())).toBeNull();
    });

    it("names each entry once, and the proposals and changes apart from entries", () => {
        const r = review({
            expired: group(["e1", "e2"]),
            refused: group(["e2", "e3"]),
            duplicates: { count: 1, groups: [[{ id: "e4", label: "" }, { id: "e5", label: "" }]] },
            proposals: group(["p1"]),
            agent_changes: { count: 2, seqs: [7, 8] },
        });
        expect(reviewSubjects(r).sort()).toEqual(["change:7", "change:8", "e1", "e2", "e3", "e4", "e5", "proposal:p1"]);
    });

    it("is one notice that opens the Vault, with the breakdown as its words", () => {
        const f = vaultReviewFinding(review({ expired: group(["e1", "e2"]), refused: group(["e3"]) }));
        expect(f?.key).toBe("vault-review");
        expect(f?.action).toEqual({ kind: "open-vault" });
        expect(f?.subjects).toEqual(["e1", "e2", "e3"]);
        expect(f?.breakdown?.find((p) => p.key.endsWith("expired"))?.subjects).toEqual(["e1", "e2"]);
        expect(f?.snooze).toEqual(["1d", "1w", "version"]);
    });
});

describe("the breakdown of a notice", () => {
    it("is worded from what is still to look at, so a dismissed subject is not reported again", () => {
        const f = vaultReviewFinding(review({ expired: group(["e1", "e2", "e3"]), no_site: group(["n1"]) }))!;
        const [all] = visibleNotices([f], [], NOW, "1.0");
        expect(String(all.params.parts)).toContain("3");
        expect(String(all.params.parts)).toContain("1");
        const [later] = visibleNotices([f], [state({ dismissed: ["e1", "e2", "e3"] })], NOW, "1.0");
        expect(later.visible).toEqual(["n1"]);
        expect(String(later.params.parts)).not.toContain("3");
        expect(String(later.params.parts)).not.toMatch(/past their date/);
        expect(String(later.params.parts)).toMatch(/no site/);
    });
});

describe("runChecks", () => {
    it("drops a check that fails or finds nothing, and keeps the others", async () => {
        const ok = finding({ key: "ok" });
        const out = await runChecks([
            { id: "a", run: async () => ok },
            { id: "b", run: async () => Promise.reject(new Error("no Vault")) },
            { id: "c", run: async () => null },
        ]);
        expect(out).toEqual([ok]);
    });
});

describe("Muse Code's sandbox setup notice", () => {
    it("is raised only when the check says the setup is still to do", () => {
        const f = museSandboxFinding("setup_required");
        expect(f?.key).toBe("muse-sandbox-setup");
        expect(f?.action).toEqual({ kind: "open-connectors", section: "accounts" });
        expect(museSandboxFinding("ready")).toBeNull();
        expect(museSandboxFinding("unknown")).toBeNull();
    });

    it("comes back at the next check until the setup is done, and a snooze holds it back", () => {
        const f = museSandboxFinding("setup_required") as Finding;
        expect(visibleNotices([f], [], NOW, "1.0")).toHaveLength(1);
        const snoozed = state({ key: "muse-sandbox-setup", snooze_until_ms: NOW + DAY });
        expect(visibleNotices([f], [snoozed], NOW, "1.0")).toHaveLength(0);
        expect(visibleNotices([], [], NOW, "1.0")).toHaveLength(0);
    });
});

describe("the Cloud sign-in that is about to end", () => {
    const day = 24 * 60 * 60 * 1000;
    const now = 1_000 * day;
    const status = (leftMs: number, over: Record<string, unknown> = {}) => ({ connected: true, needsReauth: false, signInEndsAt: (now + leftMs) / 1000, ...over });

    it("says nothing until three days before, nor once it has ended or a new sign-in is already asked for", () => {
        expect(cloudSignInFinding(status(3 * day + 1000), now)).toBeNull();
        expect(cloudSignInFinding(status(0), now)).toBeNull();
        expect(cloudSignInFinding(status(2 * day, { needsReauth: true }), now)).toBeNull();
        expect(cloudSignInFinding(status(2 * day, { connected: false }), now)).toBeNull();
        expect(cloudSignInFinding({ connected: true }, now)).toBeNull();
    });

    it("is not held back on the last day by a snooze of the earlier notice, and can't be snoozed then", () => {
        const ahead = cloudSignInFinding(status(day + 1000), now)!;
        const last = cloudSignInFinding(status(day), now)!;
        const snoozed = [{ key: ahead.key, dismissed: [], told: ahead.subjects, snooze_until_ms: now + day, snooze_version: "" }];
        expect(visibleNotices([ahead], snoozed, now, "1")).toEqual([]);
        expect(visibleNotices([last], snoozed, now, "1")).toHaveLength(1);
        expect(last.snooze).toEqual([]);
    });

    it("raises it three days ahead, and as a new one on the last day", () => {
        const ahead = cloudSignInFinding(status(3 * day), now)!;
        const last = cloudSignInFinding(status(day), now)!;
        expect([ahead.severity, last.severity]).toEqual(["info", "warning"]);
        expect(ahead.action).toEqual({ kind: "cloud-sign-in" });
        // Dismissed on the first day, told once more on the last: the subjects differ.
        const dismissed = [{ key: ahead.key, dismissed: ahead.subjects, told: ahead.subjects, snooze_until_ms: 0, snooze_version: "" }];
        expect(visibleNotices([ahead], dismissed, now, "1")).toEqual([]);
        const sameSignIn = cloudSignInFinding(status(3 * day), now + 2 * day)!;
        expect(visibleNotices([sameSignIn], dismissed, now + 2 * day, "1")).toHaveLength(1);
    });
});
