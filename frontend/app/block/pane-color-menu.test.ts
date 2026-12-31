// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setMetaCommand = vi.fn().mockResolvedValue(undefined);
const setAgentContentCommand = vi.fn().mockResolvedValue(undefined);
const setConfigCommand = vi.fn().mockResolvedValue(undefined);
const getAgentContentCommand = vi.fn().mockResolvedValue(null);
const listAgents = vi.fn();
let paneMeta: Record<string, unknown> | undefined;
let paneColors: Record<string, string | number | null> | undefined;

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetMetaCommand: (...args: unknown[]) => setMetaCommand(...args),
        SetAgentContentCommand: (...args: unknown[]) => setAgentContentCommand(...args),
        SetConfigCommand: (...args: unknown[]) => setConfigCommand(...args),
        GetAgentContentCommand: (...args: unknown[]) => getAgentContentCommand(...args),
        ListAgentDefinitionsCommand: (...args: unknown[]) => listAgents(...args),
    },
}));
vi.mock("@/app/store/block-atom-cache", () => ({
    getSettingsKeyAtom: (key: string) => () => (key === "pane:colors" ? paneColors : undefined),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (t: string, id: string) => `${t}:${id}`,
        getMuxObjectAtom: () => () => (paneMeta ? { meta: paneMeta } : undefined),
    },
}));

import { applyColorToAllPanes, setPaneColor, setWidgetColor } from "./pane-color-menu";
import { forgetSavedBackdrop } from "@/app/backdrop/saved-backdrop";
import { contrastRatio, paneRoleColor } from "./pane-color-scheme";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { slotById } from "@/app/theme/palette";

// 2026-10-02 (REPORT_PANE_TAB_COLOR_BEST_PRACTICES_2026_10_02.md §6 P3): the
// header is a subtle OKLCH tint of the identity in BOTH themes.
describe("paneRoleColor headerTint — dark theme (default)", () => {
    it("uses the explicit pick when one is present — regardless of any identity hex", () => {
        expect(paneRoleColor(120, "#3535d4", false, "headerTint")).toBe(paneRoleColor(120, undefined, false, "headerTint"));
    });

    it("gives an agent's persisted identity hex the same header as an explicit pick of its slot — one system for both sources", () => {
        for (const id of ["red", "green", "violet"]) {
            expect(paneRoleColor(undefined, slotById(id)!.hex, false, "headerTint")).toBe(
                paneRoleColor(undefined, id, false, "headerTint"),
            );
        }
    });

    it("is a subtle tint at the neutral header's lightness, not a saturated fill", () => {
        // The neutral dark header is hsl(220, 12%, 16%) = #24272e.
        expect(contrastRatio(paneRoleColor(undefined, "red", false, "headerTint")!, "#24272e")).toBeLessThan(1.15);
    });

    it("returns undefined when there is no color source at all", () => {
        expect(paneRoleColor(undefined, undefined, false, "headerTint")).toBeUndefined();
    });
});

describe("paneRoleColor headerTint — light theme", () => {
    it("is a subtle tint near white, not the identity at full strength", () => {
        const header = paneRoleColor(undefined, "green", true, "headerTint")!;
        expect(header).not.toBe(paneRoleColor(undefined, "green", true, "identity"));
        expect(contrastRatio(header, "#ffffff")).toBeLessThan(1.2);
    });

    it("returns undefined when there is no color source at all, same as the dark-theme case", () => {
        expect(paneRoleColor(undefined, undefined, true, "headerTint")).toBeUndefined();
    });
});

// A pick is a save that gives up, so that the pane can say it was not kept.
const saving = { timeout: 10_000 };
describe("setPaneColor", () => {
    beforeEach(() => {
        setMetaCommand.mockClear();
        setAgentContentCommand.mockClear();
    });

    it("writes frame:color and clears the older frame:hue via SetMetaCommand", () => {
        setPaneColor("block-1", "blue");
        expect(setMetaCommand).toHaveBeenCalledWith(
            {},
            { oref: "block:block-1", meta: { "frame:color": "blue", "frame:hue": null } }, saving,
        );
    });

    it("writes a retired id as the slot it became", () => {
        setPaneColor("block-1", "azure", "agent-42");
        expect(setMetaCommand).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "frame:color": "blue", "frame:hue": null } }, saving);
        expect(setAgentContentCommand).toHaveBeenCalledWith({}, { agent_id: "agent-42", content_type: "ui:color", content: slotById("blue")!.hex });
    });

    it("stores Black as #000000 for an agent", () => {
        setPaneColor("block-1", "black", "agent-42");
        expect(setMetaCommand).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "frame:color": "black", "frame:hue": null } }, saving);
        expect(setAgentContentCommand).toHaveBeenCalledWith({}, { agent_id: "agent-42", content_type: "ui:color", content: "#000000" });
    });

    it("persists the slot's stored hex as the agent's identity color when an agentId is given", () => {
        setPaneColor("block-1", "blue", "agent-42");
        expect(setAgentContentCommand).toHaveBeenCalledWith(
            {},
            { agent_id: "agent-42", content_type: "ui:color", content: slotById("blue")!.hex },
        );
    });

    it("does NOT touch agent identity when no agentId is given (non-agent pane)", () => {
        setPaneColor("block-1", "blue");
        expect(setAgentContentCommand).not.toHaveBeenCalled();
    });

    it("does NOT touch agent identity on 'Default' (null), even with an agentId — clearing one pane's color must not reset the agent's color everywhere else", () => {
        setPaneColor("block-1", null, "agent-42");
        expect(setMetaCommand).toHaveBeenCalledWith(
            {},
            { oref: "block:block-1", meta: { "frame:color": null, "frame:hue": null } }, saving,
        );
        expect(setAgentContentCommand).not.toHaveBeenCalled();
    });

    it("treats a name that is not a slot as Default, never storing it", () => {
        setPaneColor("block-1", "mauve", "agent-42");
        expect(setMetaCommand).toHaveBeenCalledWith(
            {},
            { oref: "block:block-1", meta: { "frame:color": null, "frame:hue": null } }, saving,
        );
        expect(setAgentContentCommand).not.toHaveBeenCalled();
    });
});

// SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.4 and §3.7.
describe("setPaneColor and the pane's backdrop", () => {
    const hue = (id: string) => ({ kind: "builtin", id, polarity: "follow", version: 1 });
    const written = () => setMetaCommand.mock.calls.map((c) => c[1].meta).filter((m) => "backdrop" in m);
    const settle = () => new Promise((r) => setTimeout(r, 0));

    beforeEach(() => {
        forgetSavedBackdrop("agent-42");
        setMetaCommand.mockClear();
        getAgentContentCommand.mockReset().mockResolvedValue({ content: "border" });
        listAgents.mockReset().mockResolvedValue([{ id: "agent-42" }]);
        paneMeta = { view: "agent", agentId: "agent-42", "frame:activebordercolor": slotById("teal")!.hex, backdrop: hue("teal") };
        // The pane shows a pick at once, as the store does.
        setMetaCommand.mockImplementation((_client, { meta }) => {
            paneMeta = { ...paneMeta, ...meta };
            return Promise.resolve();
        });
    });
    afterEach(() => void setMetaCommand.mockReset().mockResolvedValue(undefined));

    it("follows a new border color, and Default goes back to the pane's own", async () => {
        // Both before srv has said what the agent saved.
        setPaneColor("block-1", "rose", "agent-42");
        setPaneColor("block-1", null, "agent-42");
        await settle();
        expect(written()).toEqual([{ backdrop: hue("rose") }, { backdrop: hue("teal") }]);
    });

    it("leaves a backdrop that was not the old border's hue", async () => {
        for (const backdrop of [hue("amber"), null]) {
            paneMeta = { ...paneMeta, "frame:color": null, backdrop };
            setPaneColor("block-1", "rose", "agent-42");
            await settle();
        }
        expect(written()).toEqual([]);
    });

    it("clears it for a black or white border", async () => {
        setPaneColor("block-1", "black", "agent-42");
        await settle();
        expect(written()).toEqual([{ backdrop: null }]);
    });

    it("follows the border for an agent with no choice saved", async () => {
        getAgentContentCommand.mockResolvedValue(null);
        setPaneColor("block-1", "rose", "agent-42");
        await settle();
        expect(written()).toEqual([{ backdrop: hue("rose") }]);
    });

    it("gives a template's pane none", async () => {
        getAgentContentCommand.mockResolvedValue(null);
        listAgents.mockResolvedValue([{ id: "another-agent" }]);
        setPaneColor("block-1", "rose", "agent-42");
        await settle();
        expect(written()).toEqual([]);
    });

    it("leaves the backdrop alone when the choice can't be read, or whether it is a template", async () => {
        getAgentContentCommand.mockRejectedValueOnce(new Error("no answer"));
        setPaneColor("block-1", "rose", "agent-42");
        await settle();
        getAgentContentCommand.mockResolvedValue(null);
        listAgents.mockRejectedValueOnce(new Error("no answer"));
        setPaneColor("block-1", "rose", "agent-42");
        await settle();
        expect(written()).toEqual([]);
    });

    it("leaves a backdrop the person picked, or None", async () => {
        for (const content of ["none", JSON.stringify(hue("amber"))]) {
            getAgentContentCommand.mockResolvedValue({ content });
            setPaneColor("block-1", "rose", "agent-42");
            await settle();
        }
        expect(written()).toEqual([]);
    });

    it("leaves a pane that is not an agent's", async () => {
        paneMeta = { view: "term", agentId: "agent-42" };
        setPaneColor("block-1", "rose", "agent-42");
        await settle();
        expect(written()).toEqual([]);
    });
});

describe("setWidgetColor", () => {
    beforeEach(() => {
        setConfigCommand.mockClear();
        paneColors = undefined;
    });
    const written = () => setConfigCommand.mock.calls.at(-1)?.[1];

    it("adds a widget's color to the others already set", () => {
        paneColors = { browser: "green" };
        setWidgetColor("term", "violet");
        expect(written()).toEqual({ "pane:colors": { browser: "green", term: "violet" } });
    });

    it("keeps an older number the user still has for another widget", () => {
        paneColors = { browser: 90 };
        setWidgetColor("term", "violet");
        expect(written()).toEqual({ "pane:colors": { browser: 90, term: "violet" } });
    });

    it("writes null for None, which is not the same as unset", () => {
        setWidgetColor("term", null);
        expect(written()).toEqual({ "pane:colors": { term: null } });
    });

    it("removes the key on undefined, returning the widget to its built-in color", () => {
        paneColors = { browser: "green", term: "violet" };
        setWidgetColor("term", undefined);
        expect(written()).toEqual({ "pane:colors": { browser: "green" } });
    });

    it("removes a color saved under the widget's former id, so a reset sticks", () => {
        const unregister = registerPaneTab({ apiVersion: 1, view: "t-new", aliases: ["t-old"], label: "N", icon: "square", create: () => ({}) as never });
        try {
            paneColors = { "t-old": 90, browser: "amber" };
            setWidgetColor("t-new", undefined);
            expect(written()).toEqual({ "pane:colors": { browser: "amber" } });
            paneColors = { "t-old": 90 };
            setWidgetColor("t-new", "violet");
            expect(written()).toEqual({ "pane:colors": { "t-new": "violet" } });
        } finally {
            unregister();
        }
    });

    it("deletes the whole setting when the last key goes", () => {
        paneColors = { term: "violet" };
        setWidgetColor("term", undefined);
        expect(written()).toEqual({ "pane:colors": null });
    });
});

describe("applyColorToAllPanes", () => {
    beforeEach(() => {
        setConfigCommand.mockClear();
        setMetaCommand.mockClear();
        paneColors = undefined;
    });

    it("makes the pick the widget's color and clears the pane's own pick", () => {
        applyColorToAllPanes("block-1", "term", "violet");
        expect(setConfigCommand).toHaveBeenCalledWith({}, { "pane:colors": { term: "violet" } }, saving);
        expect(setMetaCommand).toHaveBeenCalledWith(
            {},
            { oref: "block:block-1", meta: { "frame:color": null, "frame:hue": null } }, saving,
        );
    });
});
