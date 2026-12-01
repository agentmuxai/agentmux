// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// A person's open of a bare view goes through the resolver (R15). Each request is also read by the real parser, so a
// view the registry has no link for fails here, though the resolver is mocked.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { DestinationRequest } from "./open-types";
import { formatLink, parseLink } from "./parse";

const open = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" })));
vi.mock("./open", () => ({ openDestination: open }));

import { openSectionForPerson, openViewForPerson } from "./open-view";

afterEach(() => open.mockClear());

describe("openViewForPerson", () => {
    it("opens the view itself as the person's own open, by how they asked", async () => {
        await openViewForPerson("swarm");
        expect(open).toHaveBeenLastCalledWith({ view: "swarm" }, { source: { kind: "person", via: "click" } });
        await openViewForPerson("settings", "keyboard");
        expect(open).toHaveBeenLastCalledWith({ view: "settings" }, { source: { kind: "person", via: "keyboard" } });
    });

    it("names only views the registry links to: each caller's view reads back as its link", () => {
        for (const view of ["swarm", "kanban", "settings", "help", "audit", "toolchain"]) {
            const req: DestinationRequest = { view };
            const read = parseLink(formatLink({ ...req, values: {}, params: {} }));
            expect(read.ok === false ? read.code : read.link.canonical).toBe(`agentmux://${view}`);
        }
    });
});

describe("openSectionForPerson", () => {
    it("opens the view on its section as the person's own open, and the request reads back as its link", async () => {
        await openSectionForPerson("audit", "conversations", "palette");
        const req = { view: "audit", place: "section", values: { section: "conversations" } };
        expect(open).toHaveBeenLastCalledWith(req, { source: { kind: "person", via: "palette" } });
        const read = parseLink(formatLink({ ...req, params: {} }));
        expect(read.ok === false ? read.code : read.link.canonical).toBe("agentmux://audit/conversations");
    });
});
