// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { attentionLook, chooserNoticeText, DIALOG_MESSAGE_MAX, dialogMessage, frameNoticeText, isTestPayment, noticeText } from "./attention-kinds";

const a = (over: Partial<BrowserAttention>): BrowserAttention => ({ id: "1", kind: "approval", ...over });

describe("attentionLook", () => {
    it("keeps each existing kind's buttons", () => {
        expect(attentionLook(a({ kind: "handoff" }))).toMatchObject({ yes: "Done", answer: "done", no: "Cancel" });
        expect(attentionLook(a({ kind: "navigation" }))).toMatchObject({ yes: "Allow", no: "Block" });
        expect(attentionLook(a({ kind: "bypass" }))).toMatchObject({ yes: "Allow auto-approve", no: "No" });
        expect(attentionLook(a({ kind: "approval" }))).toMatchObject({ yes: "Approve", answer: "approve" });
    });

    it("shows the host's own line on a local notice, with nothing to go back from", () => {
        const look = attentionLook(a({ kind: "notice", local: true, message: "Couldn't copy the link." }));
        expect(look).toMatchObject({ text: "Couldn't copy the link.", no: "Dismiss", promptClass: "notice" });
        expect(look.back).toBeFalsy();
        expect(look.showUrl).toBeFalsy();
    });

    it("asks whether another agent may drive the pane, with Not now as the way out", () => {
        expect(attentionLook(a({ kind: "take" }))).toMatchObject({ yes: "Allow", answer: "approve", no: "Not now", promptClass: "allow" });
    });

    it("answers a page's dialog in the browser's own words", () => {
        expect(attentionLook(a({ kind: "dialog", dialogKind: "confirm" }))).toMatchObject({ yes: "OK", no: "Cancel" });
    });

    it("shows the address a navigation question is about", () => {
        expect(attentionLook(a({ kind: "navigation" }))).toMatchObject({ showUrl: true, promptClass: "allow" });
        expect(attentionLook(a({ kind: "handoff" })).showUrl).toBeFalsy();
    });

    it("offers Back and Dismiss on a notice, and Allow only when srv can still add the site", () => {
        const withAllow = attentionLook(a({ kind: "notice", allow: true, origin: "https://accounts.google.com" }));
        expect(withAllow).toMatchObject({ back: true, yes: "Allow", answer: "approve", no: "Dismiss" });
        expect(attentionLook(a({ kind: "notice", allow: false })).yes).toBeUndefined();
    });

    // Spec SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §3.
    it("gives each kind its class: magenta is the hand-off's alone", () => {
        const cls = (over: Partial<BrowserAttention>) => attentionLook(a(over)).promptClass;
        expect(cls({ kind: "handoff" })).toBe("your-turn");
        expect(cls({ kind: "take" })).toBe("allow");
        expect(cls({ kind: "navigation" })).toBe("allow");
        expect(cls({ kind: "dialog", dialogKind: "alert" })).toBe("allow");
        expect(cls({ kind: "bypass" })).toBe("confirm");
        expect(cls({ kind: "line" })).toBe("confirm");
        expect(cls({ kind: "approval" })).toBe("confirm");
        const all = ["handoff", "take", "navigation", "dialog", "bypass", "line", "approval", "notice"] as const;
        for (const kind of all) expect(cls({ kind }) === "your-turn", kind).toBe(kind === "handoff");
    });

    it("keeps Allow the accented button where it unblocks the pane", () => {
        expect(attentionLook(a({ kind: "notice", url: "https://x.example", allow: true })).tone).toBe("accent");
        expect(attentionLook(a({ kind: "notice", frame: true, allow: true })).tone).toBe("accent");
        expect(attentionLook(a({ kind: "handoff" })).tone).toBeUndefined();
    });

    it("tells a notice that stopped something (Blocked) from one that only informs (Notice)", () => {
        const cls = (over: Partial<BrowserAttention>) => attentionLook(a({ kind: "notice", ...over })).promptClass;
        expect(cls({ url: "https://x.example", why: "no" })).toBe("blocked");
        expect(cls({ chooser: "choose a file" })).toBe("blocked");
        expect(cls({ frame: true, allow: true })).toBe("notice");
        expect(cls({ local: true, message: "Couldn't copy the link." })).toBe("notice");
    });
});

describe("frameNoticeText", () => {
    it("tells the person a frame is from a site the pane isn't limited to, with Allow and Dismiss and no Back", () => {
        const n = a({ kind: "notice", frame: true, allow: true, origin: "https://forms.example.gov", url: "https://forms.example.gov" });
        expect(frameNoticeText(n)).toBe(
            "A frame on this page is from forms.example.gov, which this pane isn't limited to, so the agent can read it but can't act in it. Allow adds the site; nothing reloads.",
        );
        const look = attentionLook(n);
        expect(look).toMatchObject({ yes: "Allow", answer: "approve", no: "Dismiss", text: frameNoticeText(n) });
        expect(look.back).toBeUndefined();
        expect(look.showUrl).toBeUndefined();
    });
});

describe("noticeText", () => {
    it("says where the pane is limited to, where the page tried to go, and why it stopped", () => {
        const n = a({
            kind: "notice",
            sites: ["https://github.com"],
            origin: "https://accounts.google.com",
            url: "https://accounts.google.com/o/oauth2",
            why: "You blocked it.",
        });
        expect(noticeText(n)).toBe(
            "Stopped: this pane is limited to github.com, and the page tried to go to accounts.google.com. You blocked it.",
        );
        expect(attentionLook(n).text).toBe(noticeText(n));
    });

    it("falls back to the address when it has no site, and names a popup", () => {
        expect(noticeText(a({ kind: "notice", url: "data:,x", sites: [] }))).toBe(
            "Stopped: this pane is limited to some sites, and the page tried to go to data:,x.",
        );
        expect(noticeText(a({ kind: "notice", popup: true, origin: "https://b.example", sites: ["https://a.example"] }))).toContain(
            "tried to open a window at b.example",
        );
    });
});

describe("chooserNoticeText", () => {
    it("tells the person a cancelled file chooser is theirs after Take over, and offers only Dismiss", () => {
        const n = a({ kind: "notice", chooser: "choose a file" });
        expect(chooserNoticeText(n)).toBe(
            "The page asked to choose a file, but an agent drives this pane, so AgentMux cancelled it. Use Take over, then click again to choose a file yourself.",
        );
        expect(attentionLook(n)).toMatchObject({ no: "Dismiss", text: chooserNoticeText(n) });
        expect(attentionLook(n).yes).toBeUndefined();
        expect(attentionLook(n).back).toBeFalsy();
        expect(attentionLook(n).showUrl).toBeFalsy();
    });

    it("names several files and a folder in their own words", () => {
        expect(chooserNoticeText(a({ kind: "notice", chooser: "choose several files" }))).toContain("to choose files,");
        expect(chooserNoticeText(a({ kind: "notice", chooser: "choose a folder" }))).toContain("click again to choose a folder yourself");
    });
});

describe("dialogMessage", () => {
    it("shows the page's words trimmed and clipped", () => {
        expect(dialogMessage("  Are you sure?  ")).toBe("Are you sure?");
        expect(dialogMessage(undefined)).toBe("");
        const long = dialogMessage("x".repeat(DIALOG_MESSAGE_MAX + 10));
        expect(long.length).toBe(DIALOG_MESSAGE_MAX + 1);
        expect(long.endsWith("…")).toBe(true);
    });
});

describe("isTestPayment", () => {
    it("is true only for an approval the host marked as a Stripe test payment", () => {
        expect(isTestPayment(a({ test_payment: "stripe" }))).toBe(true);
        expect(isTestPayment(a({}))).toBe(false);
        expect(isTestPayment(a({ test_payment: "other" }))).toBe(false);
        expect(isTestPayment(a({ kind: "handoff", test_payment: "stripe" }))).toBe(false);
    });
});
