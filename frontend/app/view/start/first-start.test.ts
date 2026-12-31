// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Who sees the first start: a new install, or a person who asked for it. An upgrade never does. */

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ atoms: {} }));
vi.mock("@/app/store/mos", () => ({}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ ObjectService: {} }));

import type { AgentDefinition } from "@/app/store/rpc-api";

import { wantsFirstStart } from "./first-start";

const def = (over: Partial<AgentDefinition>) => ({ id: "x", provider: "claude", is_seeded: 0, ...over }) as AgentDefinition;
const template = def({ id: "tpl", is_seeded: 1 });
const own = def({ id: "mine" });
const foreman = def({ id: "f", seat: { role: "foreman" } as AgentDefinition["seat"] });

describe("wantsFirstStart", () => {
    it("shows on a new install with only templates", () => {
        expect(wantsFirstStart("pending", [template])).toBe(true);
    });

    it("never shows on its own to an upgrade, which has no state", () => {
        expect(wantsFirstStart("", [template])).toBe(false);
    });

    it("does not show once the person has an agent of their own", () => {
        expect(wantsFirstStart("pending", [template, own])).toBe(false);
    });

    it("waits for the agent list: an empty one has not loaded", () => {
        expect(wantsFirstStart("pending", [])).toBe(false);
    });

    it("comes back when asked for, and not while there is a foreman", () => {
        expect(wantsFirstStart("open", [template, own])).toBe(true);
        expect(wantsFirstStart("open", [template, foreman])).toBe(false);
        expect(wantsFirstStart("skipped", [template])).toBe(false);
    });
});
