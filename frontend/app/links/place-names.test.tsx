// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A place an agent's reply names by its own label, `Connectors > Assistants`, is a link to it. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-names", () => ({ followAgentNames: () => {}, agentRoster: () => [] }));
vi.mock("@/app/store/srv-info", () => ({ srvInfo: () => ({ hostName: "here" }) }));

import { Markdown } from "@/app/element/markdown";
import { t } from "@/app/i18n/i18n";
import { buildPlaceIndex } from "./entities/indexes";

const index = buildPlaceIndex((key) => t(key));
const found = (text: string) => index.find(text).map((f) => [f.label, f.href]);

const surface = { author: { kind: "agent" as const, id: "pane-1", confined: false }, places: true };
const mount = (text: string, entities: typeof surface | { author: (typeof surface)["author"] } = surface) =>
    render(() => <Markdown text={text} scrollable={false} entities={entities} />).container;
const places = (c: Element) => [...c.querySelectorAll("a.place-link")].map((a) => [a.textContent, a.getAttribute("href")]);

afterEach(cleanup);

describe("the words that name a place", () => {
    it("are the view's and the place's own labels, with either separator", () => {
        expect(found("Open Connectors > Assistants, then Settings › Recording.")).toEqual(
            expect.arrayContaining([
                ["Connectors > Assistants", "agentmux://connectors/assistants"],
                ["Settings › Recording", "agentmux://settings/recording"],
            ])
        );
        expect(found("Mind > Workspace instructions")).toEqual([["Mind > Workspace instructions", "agentmux://memory/global"]]);
        expect(found("Kanban > Open pull requests")).toEqual([["Kanban > Open pull requests", "agentmux://kanban/pulls"]]);
        expect(found("Settings > Window & Panes")).toEqual([["Settings > Window & Panes", "agentmux://settings/window"]]);
    });

    it("are never one word, a longer word, another pair or another case", () => {
        for (const text of ["Open Settings.", "Settings > Recordings", "MySettings > Recording", "Settings > Assistants", "settings > recording", "Settings -> Recording"]) {
            expect(found(text), text).toEqual([]);
        }
    });
});

describe("a place in an agent's reply", () => {
    it("is one link with the words as written, and no second label beside it", () => {
        const c = mount("Add it in **Connectors > Assistants** or under Vault > API keys.");
        expect(places(c)).toEqual([
            ["Connectors > Assistants", "agentmux://connectors/assistants"],
            ["Vault > API keys", "agentmux://vault/api-keys"],
        ]);
        expect(c.querySelector(".place-link-real")).toBeNull();
        expect(c.textContent).toContain("Add it in Connectors > Assistants or under Vault > API keys.");
    });

    it("is not one inside code or a quoted block, or on a surface that is not a reply", () => {
        expect(places(mount("`Settings > Recording`\n\n```\nSettings > Recording\n```\n\n> Settings > Recording"))).toEqual([]);
        expect(places(mount("Settings > Recording", { author: surface.author }))).toEqual([]);
    });
});
