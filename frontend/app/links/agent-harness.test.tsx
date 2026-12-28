// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/** A link to an agent says which harness's logo stands before it, on every surface that draws one. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LanInstance } from "@/types/rpc/LanInstance";

type Entry = { id: string; slug: string; name: string; provider: string };

// Reactive lists, as the real stores are, so one that arrives after the text is drawn reaches the links.
vi.mock("@/app/store/agent-names", async (orig) => {
    const { createSignal } = await import("solid-js");
    const [agentRoster, setRoster] = createSignal<Entry[]>([]);
    return { ...(await orig<object>()), followAgentNames: () => {}, agentRoster, setRoster };
});
vi.mock("@/app/store/global", async (orig) => {
    const { createSignal } = await import("solid-js");
    const [lanInstancesAtom, setLanInstances] = createSignal<unknown[]>([]);
    return { ...(await orig<object>()), lanInstancesAtom, setLanInstances };
});

import { Markdown } from "@/app/element/markdown";
import * as names from "@/app/store/agent-names";
import * as globals from "@/app/store/global";
import { Linkified } from "./linkified";

const setRoster = (names as unknown as { setRoster: (e: Entry[]) => void }).setRoster;
const setPeers = (peers: Partial<LanInstance>[]) => (globals as unknown as { setLanInstances: (p: unknown[]) => void }).setLanInstances(peers);

const agent = (id: string, name: string, provider: string): Entry => ({ id, slug: id, name, provider });

/** The harness each link under `el` names, by its words; null is a link that keeps the robot head. */
function harnesses(el: Element): Record<string, string | null> {
    return Object.fromEntries([...el.querySelectorAll("a")].map((a) => [a.textContent ?? "", a.getAttribute("data-harness")]));
}

beforeEach(() => {
    setPeers([]);
    setRoster([agent("ada-1", "Ada", "claude"), agent("bruno", "Bruno", "codex"), agent("odd", "Odd", "something-new")]);
});
afterEach(cleanup);

const link = (words: string, id: string) => `[${words}](agentmux://agent/${id})`;

describe("the harness of an agent link", () => {
    it("is the agent's, whether the address holds its id or its name", () => {
        const text = [link("by id", "ada-1"), link("by name", "bruno"), link("shouted", "ADA-1")].join(" ");
        const { container } = render(() => <Markdown text={text} scrollable={false} linkIcons />);
        expect(harnesses(container)).toEqual({ "by id": "claude", "by name": "codex", shouted: "claude" });
    });

    it("is not said for an agent nobody knows, a harness with no logo, or another kind of link", () => {
        const text = [link("gone", "nomad"), link("odd", "odd"), "[a page](https://example.com/ada-1)"].join(" ");
        const { container } = render(() => <Markdown text={text} scrollable={false} linkIcons />);
        expect(harnesses(container)).toEqual({ gone: null, odd: null, "a page": null });
    });

    it("is not said where links have no icons", () => {
        const { container } = render(() => <Markdown text={link("Ada", "ada-1")} scrollable={false} />);
        expect(harnesses(container)).toEqual({ Ada: null });
    });

    it("arrives on the link already drawn when the list of agents loads after the text", () => {
        setRoster([]);
        const { container } = render(() => <Markdown text={link("Ada", "ada-1")} scrollable={false} linkIcons />);
        const before = container.querySelector("a")!;
        expect(before.getAttribute("data-harness")).toBeNull();
        setRoster([agent("ada-1", "Ada", "claude")]);
        expect(before.getAttribute("data-harness")).toBe("claude");
        expect(container.querySelector("a")).toBe(before);
    });

    it("is said for a name recognised in plain text (the Kanban)", () => {
        const { container } = render(() => <Linkified text="ask Ada and Bruno" />);
        expect(harnesses(container)).toEqual({ Ada: "claude", Bruno: "codex" });
    });

    it("is another computer's for an agent this one does not have, and this one's where both have the name", () => {
        setPeers([{ agent_providers: { nia: "grok", Ada: "pi" } }]);
        const { container } = render(() => <Markdown text={[link("there", "nia"), link("here", "ada")].join(" ")} scrollable={false} linkIcons />);
        expect(harnesses(container)).toEqual({ there: "grok", here: "claude" });
    });

    it("is the harness's own id for an agent stored under another name of it", () => {
        setRoster([agent("cc", "Cy", "claude-code"), agent("cx", "Dee", "codex-cli"), agent("ag", "Eve", "antigravity"), agent("twin-a", "Twin", "claude"), agent("twin-b", "Twin", "claude-code")]);
        const { container } = render(() => <Markdown text={[link("a", "cc"), link("b", "cx"), link("c", "ag"), link("both", "twin")].join(" ")} scrollable={false} linkIcons />);
        expect(harnesses(container)).toEqual({ a: "claude", b: "codex", c: "agy", both: "claude" });
    });

    it("is not said when agents of one name run different harnesses", () => {
        setRoster([agent("twin-a", "Twin", "claude"), agent("twin-b", "Twin", "codex")]);
        const { container } = render(() => <Markdown text={[link("either", "twin"), link("one", "twin-b")].join(" ")} scrollable={false} linkIcons />);
        expect(harnesses(container)).toEqual({ either: null, one: "codex" });
    });
});
