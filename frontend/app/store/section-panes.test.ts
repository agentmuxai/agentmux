// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// Connectors and Memory open at a section as the person's own open through the resolver (R15). Each request is also
// read by the real parser, so a request the resolver would refuse fails here, though the resolver is mocked.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";

const open = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" })));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: open }));

import { CONNECTORS_SECTIONS, openConnectors, openInstructionSets, openMemory } from "./section-panes";
import { onSrvInfo } from "./srv-info";

const PERSON = { source: { kind: "person", via: "click" } };

/** The link the last request is, as the resolver reads it. */
function lastLink(): string {
    const req = open.mock.calls.at(-1)?.[0] as DestinationRequest;
    const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
    expect(read.ok).toBe(true);
    return read.ok ? read.link.canonical : "";
}

afterEach(() => open.mockClear());

describe("openConnectors / openMemory", () => {
    it("open the pane at the given section through the resolver", async () => {
        await openConnectors("mcp");
        expect(open).toHaveBeenLastCalledWith({ view: "connectors", place: "section", values: { section: "mcp" } }, PERSON);
        expect(lastLink()).toBe("agentmux://connectors/mcp");
        await openMemory("skills");
        expect(lastLink()).toBe("agentmux://memory/skills");
    });

    it("open the instruction sets in Settings > Agents, at their row", async () => {
        await openInstructionSets();
        expect(open).toHaveBeenLastCalledWith(
            { view: "settings", place: "section", values: { section: "agents" }, anchor: "agents.instruction_sets" },
            PERSON,
        );
        expect(lastLink()).toBe("agentmux://settings/agents#agents.instruction_sets");
    });

    it("names the agent when asked for one's Personal memory", async () => {
        await openMemory("personal", { agentId: "uid-x" });
        expect(open).toHaveBeenLastCalledWith({ view: "memory", place: "section", values: { section: "personal" }, params: { agent: "uid-x" } }, PERSON);
        expect(lastLink()).toBe("agentmux://memory/personal?agent=uid-x");
    });

    it("default to Accounts and Workspace instructions", async () => {
        await openConnectors();
        expect(lastLink()).toBe("agentmux://connectors/accounts");
        await openMemory();
        expect(lastLink()).toBe("agentmux://memory/global");
    });

    it("opens the new sections and still parses the old History and Metrics links", async () => {
        await openMemory("conversation-history");
        expect(lastLink()).toBe("agentmux://memory/conversation-history");
        await openMemory("pollination");
        expect(lastLink()).toBe("agentmux://memory/pollination");
        await openMemory("history");
        expect(lastLink()).toBe("agentmux://memory/history");
        await openMemory("metrics");
        expect(lastLink()).toBe("agentmux://memory/metrics");
    });
});

describe("the Connectors pane's Remotes tooltip", () => {
    it("names WSL only where the server runs on Windows", () => {
        const tip = () => CONNECTORS_SECTIONS.items.find((i) => i.id === "remotes")!.tooltip;
        onSrvInfo({ version: "1", platform: "linux" });
        expect(tip()).toBe("Remote machines (SSH)");
        onSrvInfo({ version: "1", platform: "win32" });
        expect(tip()).toBe("Remote machines (SSH, WSL)");
        onSrvInfo({ version: "1" });
        expect(tip()).toBe("Remote machines (SSH)");
    });
});
