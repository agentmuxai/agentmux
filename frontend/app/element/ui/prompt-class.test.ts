// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import english from "@/app/i18n/locales/en.json";
import { classifyAsk, PROMPT_CARDS, PROMPT_CLASS_LOOK, PROMPT_CLASSES, promptClassOf, type PromptClass } from "./prompt-class";

// The inventory of the spec (section 3), by the card's id: every card the app raises has a class.
const INVENTORY: Record<string, PromptClass> = {
    "browser.handoff": "your-turn",
    "browser.take": "allow",
    "browser.navigation": "allow",
    "browser.notice": "notice",
    "browser.notice.blocked": "blocked",
    "browser.notice.chooser": "blocked",
    "browser.bypass": "confirm",
    "browser.line": "confirm",
    "browser.dialog": "allow",
    "browser.credential-use": "allow",
    "browser.signin-offer": "allow",
    "browser.auth-modal": "your-turn",
    "vault.use": "allow",
    "vault.request": "your-turn",
    "vault.proposal": "allow",
    "agent.start": "allow",
    "agent.notice": "blocked",
    "agent.shutdown": "confirm",
    "app.upgrade": "confirm",
    "desktop.request": "confirm",
    "widget.install": "allow",
    "widget.install.key-changed": "confirm",
    "pane.folder-overlap": "allow",
    "pane.pin": "allow",
    "pane.pin.key-changed": "confirm",
    "pane.service": "allow",
    "pane.service.key-changed": "confirm",
    "jekt.needs-you": "confirm",
    "ssh.approval": "allow",
    "ssh.approval.secret": "your-turn",
    "agent.question": "question",
    "agent.decision": "allow",
    "agent.decision.high-risk": "confirm",
    "confirm.destructive": "confirm",
    "confirm.window": "confirm",
    "input.countdown": "your-turn",
    "pane.media-permission": "allow",
    "notice.status": "notice",
    "agent.endpoint-notice": "notice",
};

describe("the class table", () => {
    it("classifies every card in the inventory as the spec says (an unclassed card fails here)", () => {
        for (const [id, cls] of Object.entries(INVENTORY)) {
            expect((PROMPT_CARDS as Record<string, string | undefined>)[id], id).toBe(cls);
        }
    });

    it("has a look, with a label in the dictionary, for each of the six classes", () => {
        expect([...PROMPT_CLASSES].sort()).toEqual(["allow", "blocked", "confirm", "notice", "question", "your-turn"]);
        for (const cls of PROMPT_CLASSES) {
            const look = PROMPT_CLASS_LOOK[cls];
            expect((english as Record<string, string>)[look.labelKey], cls).toBeTruthy();
            expect(look.icon, cls).toMatch(/^fa-/);
        }
    });

    it("gives each class its own icon, so the class is told by more than colour", () => {
        const icons = PROMPT_CLASSES.map((c) => PROMPT_CLASS_LOOK[c].icon);
        expect(new Set(icons).size).toBe(icons.length);
    });

    it("keeps magenta for Your turn alone", () => {
        for (const cls of PROMPT_CLASSES) {
            expect(PROMPT_CLASS_LOOK[cls].colour === "attention-color", cls).toBe(cls === "your-turn");
            expect(PROMPT_CLASS_LOOK[cls].tone === "attention", cls).toBe(cls === "your-turn");
        }
    });

    it("lists the most demanding class first, as the spec's mixed-case rule says", () => {
        expect(PROMPT_CLASSES).toEqual(["your-turn", "confirm", "blocked", "allow", "question", "notice"]);
    });
});

describe("promptClassOf", () => {
    it("is the table's class for a known card", () => {
        expect(promptClassOf("browser.handoff")).toBe("your-turn");
    });

    it("falls back to Notice for a card with no class, and warns so a new card cannot ship unclassed", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        try {
            expect(promptClassOf("some.new-card")).toBe("notice");
            expect(warn).toHaveBeenCalledWith(expect.stringContaining("some.new-card"));
        } finally {
            warn.mockRestore();
        }
    });
});

describe("classifyAsk: Confirm if any fact is true, otherwise Allow", () => {
    it("a delete cannot be undone, so it is Confirm", () => {
        expect(classifyAsk({ irreversible: true })).toBe("confirm");
    });

    it("using a saved sign-in is a routine, reversible permission, so it is Allow", () => {
        expect(classifyAsk({})).toBe("allow");
    });

    it("each of the other facts makes it Confirm", () => {
        for (const fact of ["outward", "changesSecurity", "widensPower", "runsCommand"] as const) {
            expect(classifyAsk({ [fact]: true }), fact).toBe("confirm");
        }
    });
});
