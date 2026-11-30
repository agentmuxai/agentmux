// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// Opening Settings at a section is the person's own open through the resolver (R15), never a pane open of its own.

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ open: vi.fn(async () => ({ outcome: "opened", label: "" })) }));

vi.mock("@/app/deeplinks/open", () => ({ openDestination: h.open }));

import { openSettingsAt } from "./open-settings";

const PERSON = { source: { kind: "person", via: "click" } };

beforeEach(() => h.open.mockClear());

describe("openSettingsAt", () => {
    it("opens Settings at the section through the resolver", async () => {
        await openSettingsAt("browser");
        expect(h.open).toHaveBeenCalledWith({ view: "settings", place: "section", values: { section: "browser" }, params: undefined }, PERSON);
    });

    it("points the Kanban section at a board when it is asked for one", async () => {
        await openSettingsAt("kanban", "client-x");
        expect(h.open).toHaveBeenCalledWith({ view: "settings", place: "section", values: { section: "kanban" }, params: { board: "client-x" } }, PERSON);
    });
});
