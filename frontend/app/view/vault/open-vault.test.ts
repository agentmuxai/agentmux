// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// The Vault opens at a section or an agent's request through the resolver (R15). Each request is read by the real
// parser too, so one the resolver would refuse fails here, though the resolver is mocked.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";

const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" })));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: vi.fn() }));

import { openVault } from "./open-vault";

function lastLink(): string {
    const req = resolve.mock.calls.at(-1)?.[0] as DestinationRequest;
    const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
    expect(read.ok).toBe(true);
    return read.ok ? read.link.canonical : "";
}

afterEach(() => resolve.mockClear());

describe("openVault", () => {
    it("opens the Vault, at a section, or on an agent's request, as the person's own open", async () => {
        await openVault();
        expect(lastLink()).toBe("agentmux://vault");
        await openVault("logins");
        expect(lastLink()).toBe("agentmux://vault/logins");
        await openVault("activity");
        expect(lastLink()).toBe("agentmux://vault/activity");
        await openVault(undefined, "req-1");
        expect(lastLink()).toBe("agentmux://vault/request/req-1");
        expect(resolve.mock.calls.at(-1)?.[1]).toEqual({ source: { kind: "person", via: "click" } });
    });
});
