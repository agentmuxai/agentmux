// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// MuxAPI's focus path (docs/specs/PLAN_SHORTCUT_KINKS_2026_10_10.md, A1
// and A2): a target anywhere in this window is revealed (its tab switched to,
// its pane showing it) by revealBlock (this window only), and PressKeys waits a few
// frames for the caret before refusing.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    inWindow: new Set<string>(),
    reveal: vi.fn<(blockId: string) => Promise<boolean>>(),
    /** Why a reveal that returned false failed. */
    reason: "not-found",
    /** The blocks of the showing tab whose Editor holds unsaved text. */
    unsaved: [] as string[],
}));
vi.mock("@/app/store/global", () => ({
    atoms: { modalOpen: () => false, activeTabId: () => "tab-1" },
    getApi: () => ({ listen: () => Promise.resolve(() => {}) }),
    getBlockComponentModel: () => null,
    setControlShiftDelayAtom: vi.fn(),
}));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ focusedNode: () => null }),
}));
vi.mock("@/app/util/reveal-block", () => ({
    revealBlock: async (id: string) => ((await h.reveal(id)) ? { ok: true } : { ok: false, reason: h.reason }),
}));
vi.mock("@/app/view/editor/editor-unsaved", () => ({
    confirmClosingUnsaved: vi.fn(),
    unsavedBlocks: (ids: string[]) => ids.filter((id) => h.unsaved.includes(id)),
}));
vi.mock("@/app/store/mos", () => ({
    makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
    getObjectValue: (oref: string) => (oref === "tab:tab-1" ? { blockids: ["agent", "ed"] } : null),
}));
vi.mock("@/app/store/command-registry", () => ({ commandRegistry: { run: vi.fn(() => false) } }));

import { caretInBlock, escapeWouldAnswer, focusPaneForApi, installShortcutApi, keyCommands, OPERATOR_PROMPT_OPEN, PERSONS_OWN_KEYS, operatorPromptOpen } from "./keymodel-dispatch";
import { commandRegistry } from "@/app/store/command-registry";
import { forAnAgent } from "@/app/store/agent-command";
import { keepUnsavedFromAgents } from "@/app/view/editor/editor-unsaved-reveal";

/** A pane element for `blockId` with a focusable input inside. */
function pane(blockId: string): HTMLInputElement {
    const el = document.createElement("div");
    el.setAttribute("data-blockid", blockId);
    const input = document.createElement("input");
    el.appendChild(input);
    document.body.appendChild(el);
    return input;
}

beforeEach(() => {
    h.inWindow.clear();
    h.reveal.mockReset();
    h.reason = "not-found";
    h.unsaved = [];
    h.reveal.mockImplementation(async (id) => h.inWindow.has(id));
});
afterEach(() => {
    document.body.innerHTML = "";
});

it("marks a command an agent runs as the agent's, so a tab it makes is not left to the start screen", async () => {
    installShortcutApi();
    let marked: boolean | undefined;
    vi.mocked(commandRegistry.run).mockImplementationOnce(() => ((marked = forAnAgent()), true));
    await (window as any).__agentmux_shortcuts.run("tab:new");
    expect(marked).toBe(true);
    expect(forAnAgent()).toBe(false);
});

describe("focusPaneForApi", () => {
    it("reveals a pane anywhere in this window: another tab, or a pane's hidden tab", async () => {
        h.inWindow.add("in-another-tab");
        expect(await focusPaneForApi("in-another-tab")).toBe(true);
        expect(h.reveal).toHaveBeenCalledWith("in-another-tab");
    });

    it("is false for a block that isn't in this window", async () => {
        expect(await focusPaneForApi("other-window")).toBe(false);
    });
});

describe("caretInBlock", () => {
    it("finds the caret in any element of the block", () => {
        const input = pane("b1");
        pane("b2");
        input.focus();
        expect(caretInBlock("b1")).toBe(true);
        expect(caretInBlock("b2")).toBe(false);
    });
});

describe("plan()", () => {
    type Api = { plan: (keys: string, target?: string) => Promise<{ reason?: string; events?: unknown[] }> };
    const api = (): Api => (window as unknown as { __agentmux_shortcuts: Api }).__agentmux_shortcuts;

    it("waits for a caret that lands a few frames late", async () => {
        h.inWindow.add("late");
        const input = pane("late");
        h.reveal.mockImplementation(async () => {
            setTimeout(() => input.focus(), 50);
            return true;
        });
        installShortcutApi();
        const plan = await api().plan("ctrl+shift+code:Digit1", "late");
        expect(plan.reason).toBeUndefined();
        expect(plan.events).toHaveLength(1);
    });

    it("says why a pane could not be focused: not in this window, or not brought to the front", async () => {
        installShortcutApi();
        expect((await api().plan("ctrl+shift+code:Digit1", "elsewhere")).reason).toBe("pane elsewhere is not in this window");
        h.reason = "superseded";
        expect((await api().plan("ctrl+shift+code:Digit1", "elsewhere")).reason).toBe(
            "pane elsewhere was not focused: another pane was chosen meanwhile"
        );
        h.reason = "layout-timeout";
        expect((await api().plan("ctrl+shift+code:Digit1", "elsewhere")).reason).toBe(
            "pane elsewhere did not come to the front (layout-timeout)"
        );
    });

    it("refuses when the caret never arrives", async () => {
        h.inWindow.add("stuck");
        pane("stuck");
        installShortcutApi();
        expect((await api().plan("ctrl+shift+code:Digit1", "stuck")).reason).toMatch(/didn't take keyboard focus/);
    });
});

describe("unsaved Editor text", () => {
    type Api = { run: (c: string, target?: string) => Promise<{ ran: boolean; reason?: string }>; plan: (k: string) => Promise<{ reason?: string; events?: unknown[] }>; list: () => { command: string; raw: string[] }[] };
    const api = (): Api => (window as unknown as { __agentmux_shortcuts: Api }).__agentmux_shortcuts;
    const close = vi.fn(() => true);
    let unguard: () => void;
    beforeEach(() => {
        close.mockClear();
        keyCommands.set("tab:close", close);
        h.inWindow.add("agent");
        installShortcutApi();
        unguard = keepUnsavedFromAgents(() => "tab-1");
    });
    afterEach(() => {
        keyCommands.delete("tab:close");
        unguard();
    });

    const closeKey = (): string => api().list().find((s) => s.command === "tab:close")!.raw[0];

    it("an agent does not close a tab that holds some, by the command", async () => {
        h.unsaved = ["ed"];
        const refused = await api().run("tab:close", "agent");
        expect(refused.ran).toBe(false);
        expect(refused.reason).toMatch(/^UNSAVED: ed /);
        expect(close).not.toHaveBeenCalled();
        h.unsaved = [];
        expect(await api().run("tab:close", "agent")).toEqual({ ran: true });
    });

    it("nor by its keys", async () => {
        h.unsaved = ["ed"];
        expect((await api().plan(closeKey())).reason).toMatch(/^UNSAVED: ed /);
        h.unsaved = [];
        expect((await api().plan(closeKey())).events).toHaveLength(1);
    });
});

describe("a prompt for the person", () => {
    type Api = { run: (c: string, target?: string) => Promise<unknown>; plan: (k: string, target?: string) => Promise<unknown>; set: (r: object, a: string) => Promise<unknown> };
    const api = (): Api => (window as unknown as { __agentmux_shortcuts: Api }).__agentmux_shortcuts;
    /** An element marked as a prompt for the person, inside pane `blockId` (or over the window, with none). */
    function prompt(blockId?: string): HTMLElement {
        const el = document.createElement("div");
        el.setAttribute("data-operator-only", "");
        if (blockId) {
            const host = document.querySelector(`[data-blockid="${blockId}"]`) ?? (pane(blockId), document.querySelector(`[data-blockid="${blockId}"]`)!);
            host.appendChild(el);
        } else document.body.appendChild(el);
        return el;
    }

    it("holds back a command and a key press while one is on screen over the window", async () => {
        installShortcutApi();
        const p = prompt();
        expect(operatorPromptOpen()).toBe(true);
        expect(await api().run("split:right")).toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Enter")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        p.remove();
        expect(operatorPromptOpen()).toBe(false);
        expect(await api().plan("Enter")).not.toEqual({ reason: OPERATOR_PROMPT_OPEN });
    });

    it("holds back only the pane it is in: a prompt open in another pane refuses nothing here", async () => {
        installShortcutApi();
        pane("here");
        prompt("elsewhere");
        expect(operatorPromptOpen("here")).toBe(false);
        expect(operatorPromptOpen("elsewhere")).toBe(true);
        expect(await api().run("split:right", "here")).not.toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().run("split:right", "elsewhere")).toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        h.inWindow.add("here");
        expect(await api().plan("Enter", "here")).not.toEqual({ reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Enter", "elsewhere")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        expect(await api().set({}, "agent")).toEqual({ changed: false, reason: OPERATOR_PROMPT_OPEN });
    });

    it("lets a cancel through that only closes something: the Escape command and key, in the pane that holds the prompt", async () => {
        installShortcutApi();
        h.inWindow.add("asking");
        pane("asking");
        prompt("asking");
        expect(await api().run("app:escape", "asking")).not.toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Escape", "asking")).not.toEqual({ reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan(" escape ", "asking")).not.toEqual({ reason: OPERATOR_PROMPT_OPEN });
        // Nothing else is: a key that could answer it, or a command.
        expect(await api().plan("Enter", "asking")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Escape+Enter", "asking")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        expect(await api().run("pane:close", "asking")).toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
    });

    it("holds Escape back where it would answer for the person: a card whose Escape declines it, or focus inside a prompt", async () => {
        installShortcutApi();
        h.inWindow.add("asking");
        pane("asking");
        const card = prompt("asking");
        card.setAttribute("data-operator-answers", "");
        expect(escapeWouldAnswer("asking")).toBe(true);
        expect(escapeWouldAnswer("elsewhere")).toBe(false);
        expect(await api().run("app:escape", "asking")).toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Escape", "asking")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        // Said in words the agent can act on: the person answers it.
        expect(OPERATOR_PROMPT_OPEN).toMatch(/ask them/);
        card.remove();
        // A prompt that Escape only closes, with focus inside it: the key would answer it for them, so it is held back.
        const closable = prompt("asking");
        const field = document.createElement("button");
        closable.appendChild(field);
        field.focus();
        expect(document.activeElement).toBe(field);
        expect(escapeWouldAnswer("asking")).toBe(true);
        expect(await api().plan("Escape", "asking")).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        field.blur();
        expect(escapeWouldAnswer("asking")).toBe(false);
        closable.remove();
    });

    it("holds nothing back for the status bar's Vault badge: marked operator-only so agents cannot click it, but it is the person's control, not a prompt over the panes", async () => {
        installShortcutApi();
        h.inWindow.add("here");
        pane("here");
        const badge = document.createElement("button"); // outside every pane, as the status bar is
        badge.setAttribute("data-operator-only", "");
        badge.setAttribute("data-operator-item", "");
        document.body.appendChild(badge);
        expect(operatorPromptOpen()).toBe(false);
        expect(operatorPromptOpen("here")).toBe(false);
        expect(await api().run("split:right", "here")).not.toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().plan("Enter", "here")).not.toEqual({ reason: OPERATOR_PROMPT_OPEN });
        // A real prompt beside it still holds back.
        const p = prompt();
        expect(operatorPromptOpen("here")).toBe(true);
        p.remove();
        badge.remove();
    });

    it("refuses keys while the keyboard is in the start screen, and holds nothing else back for it", async () => {
        installShortcutApi();
        h.inWindow.add("here");
        pane("here");
        const start = document.createElement("div"); // an empty tab's screen: outside every pane
        start.setAttribute("data-operator-only", "");
        start.setAttribute("data-operator-item", "");
        const box = document.createElement("input");
        start.appendChild(box);
        document.body.appendChild(start);
        expect(operatorPromptOpen("here")).toBe(false);
        box.focus();
        expect(await api().plan("Enter")).toEqual({ reason: PERSONS_OWN_KEYS });
        start.remove();
    });

    it("checks again once the target pane has focus: a prompt that opened meanwhile holds the key back", async () => {
        installShortcutApi();
        for (const [keys, marks] of [
            ["Escape", ["data-operator-only", "data-operator-answers"]],
            ["Enter", ["data-operator-only"]],
        ] as const) {
            const id = `late-${keys}`;
            const input = pane(id);
            h.reveal.mockImplementationOnce(async () => {
                const card = prompt(id);
                for (const mark of marks) card.setAttribute(mark, "");
                input.focus();
                return true;
            });
            expect(await api().plan(keys, id)).toEqual({ reason: OPERATOR_PROMPT_OPEN });
        }
    });

    it("checks again before a command runs: a prompt that opened while the pane got focus holds it back", async () => {
        installShortcutApi();
        for (const [command, marks] of [
            ["app:escape", ["data-operator-only", "data-operator-answers"]],
            ["split:right", ["data-operator-only"]],
        ] as const) {
            const id = `late-run-${command}`;
            pane(id);
            h.reveal.mockImplementationOnce(async () => {
                const card = prompt(id);
                for (const mark of marks) card.setAttribute(mark, "");
                return true;
            });
            expect(await api().run(command, id)).toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        }
    });

    it("sees no prompt in a confirm that is the person's own action (nothing is marked)", async () => {
        installShortcutApi();
        pane("replace");
        const confirm = document.createElement("div");
        confirm.className = "modal-root";
        document.querySelector('[data-blockid="replace"]')!.appendChild(confirm);
        expect(operatorPromptOpen("replace")).toBe(false);
        expect(await api().run("app:escape", "replace")).not.toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
        expect(await api().run("split:right", "replace")).not.toEqual({ ran: false, reason: OPERATOR_PROMPT_OPEN });
    });
});
