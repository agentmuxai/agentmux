// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a row of the notifications history can still do: the actions as data, what the parser takes and refuses, whether the
// target is still there, and what each one opens.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    revealBlock: vi.fn(),
    openSettingsAt: vi.fn(),
    openVault: vi.fn(),
    openExternal: vi.fn(),
    openAgent: vi.fn(),
    pushNotification: vi.fn(),
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: (...a: unknown[]) => h.revealBlock(...a) }));
vi.mock("@/app/view/settings/open-settings", () => ({ openSettingsAt: (...a: unknown[]) => h.openSettingsAt(...a) }));
vi.mock("@/app/view/vault/open-vault", () => ({ openVault: (...a: unknown[]) => h.openVault(...a) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ openExternal: (...a: unknown[]) => h.openExternal(...a) }) }));
vi.mock("@/app/store/agent-runtime-live", () => ({ openAgentInActiveTab: (...a: unknown[]) => h.openAgent(...a) }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: (...a: unknown[]) => h.pushNotification(...a) }));

import { durableActionJson, durableLabelKey, parseDurableAction, runDurableAction, targetExists, type DurableAction } from "./durable-action";

describe("parseDurableAction", () => {
    it("takes each kind with its fields", () => {
        const all: DurableAction[] = [
            { kind: "open-pane", blockId: "b1" },
            { kind: "open-settings", page: "agents" },
            { kind: "open-vault", section: "review" },
            { kind: "open-vault" },
            { kind: "open-url", url: "https://example.com/x" },
            { kind: "install-update" },
            { kind: "go-to-agent", agentId: "ann", name: "Ann" },
            { kind: "open-connectors", section: "accounts" },
            { kind: "open-connectors" },
        ];
        for (const a of all) expect(parseDurableAction(JSON.stringify(a))).toEqual(a);
    });

    it("refuses what is not an action: none, bad JSON, an unknown kind, a missing or wrong field, a link that is not https", () => {
        for (const bad of ["", "not json", "null", "[]", '{"kind":"run-script"}', '{"kind":"open-pane"}', '{"kind":"open-pane","blockId":3}', '{"kind":"open-url","url":"http://a.example"}', '{"kind":"open-url","url":"javascript:alert(1)"}', '{"kind":"go-to-agent"}']) {
            expect(parseDurableAction(bad), bad).toBeNull();
        }
        expect(parseDurableAction(undefined)).toBeNull();
        expect(parseDurableAction(JSON.stringify({ kind: "open-settings", page: "x".repeat(400) }))).toBeNull();
    });

    it("drops fields it does not know", () => {
        expect(parseDurableAction('{"kind":"open-settings","page":"agents","exec":"rm"}')).toEqual({ kind: "open-settings", page: "agents" });
    });
});

describe("durableActionJson", () => {
    it("is empty for none and for an action the parser would not take back", () => {
        expect(durableActionJson(undefined)).toBe("");
        expect(durableActionJson({ kind: "open-url", url: "http://a.example" })).toBe("");
        expect(JSON.parse(durableActionJson({ kind: "install-update" }))).toEqual({ kind: "install-update" });
    });

    it("names a label for each kind", () => {
        expect(durableLabelKey({ kind: "go-to-agent", agentId: "a" })).toBe("statusbar.notifications.action.go-to-agent");
    });
});

describe("targetExists", () => {
    const lookup = { paneExists: (id: string) => id === "here", agentExists: (id: string) => id === "ann" };

    it("asks the window about a pane and an agent, and has no target to lose for the rest", () => {
        expect(targetExists({ kind: "open-pane", blockId: "here" }, lookup)).toBe(true);
        expect(targetExists({ kind: "open-pane", blockId: "gone" }, lookup)).toBe(false);
        expect(targetExists({ kind: "go-to-agent", agentId: "ann" }, lookup)).toBe(true);
        expect(targetExists({ kind: "go-to-agent", agentId: "bob" }, lookup)).toBe(false);
        expect(targetExists({ kind: "open-settings", page: "agents" }, lookup)).toBe(true);
        expect(targetExists({ kind: "install-update" }, lookup)).toBe(true);
    });
});

describe("runDurableAction", () => {
    beforeEach(() => {
        for (const m of Object.values(h)) m.mockReset();
    });
    afterEach(() => vi.restoreAllMocks());

    it("shows a pane, opens Settings on a page and the Vault on a section, and opens a link", async () => {
        await runDurableAction({ kind: "open-pane", blockId: "b1" });
        expect(h.revealBlock).toHaveBeenCalledWith("b1", { source: "widget" });
        await runDurableAction({ kind: "open-settings", page: "keyboard" });
        expect(h.openSettingsAt).toHaveBeenCalledWith("keyboard");
        await runDurableAction({ kind: "open-vault", section: "review" });
        expect(h.openVault).toHaveBeenCalledWith("review");
        await runDurableAction({ kind: "open-url", url: "https://example.com" });
        expect(h.openExternal).toHaveBeenCalledWith("https://example.com");
    });

    it("goes to an agent, by name when it has one", async () => {
        await runDurableAction({ kind: "go-to-agent", agentId: "ann", name: "Ann" });
        expect(h.openAgent).toHaveBeenCalledWith({ agent_id: "ann", name: "Ann" });
        await runDurableAction({ kind: "go-to-agent", agentId: "bob" });
        expect(h.openAgent).toHaveBeenLastCalledWith({ agent_id: "bob", name: "bob" });
        expect(h.pushNotification).not.toHaveBeenCalled();
    });

    it("says why in a toast when srv refuses to open the agent", async () => {
        h.openAgent.mockResolvedValue("the agent is not running");
        await runDurableAction({ kind: "go-to-agent", agentId: "ann", name: "Ann" });
        expect(h.pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ type: "error", title: "Couldn't open Ann", message: "the agent is not running" }),
        );
    });

    it("opens the version panel for the update", async () => {
        const seen = vi.fn();
        window.addEventListener("agentmux:open-version-panel", seen);
        await runDurableAction({ kind: "install-update" });
        window.removeEventListener("agentmux:open-version-panel", seen);
        expect(seen).toHaveBeenCalledTimes(1);
    });
});
