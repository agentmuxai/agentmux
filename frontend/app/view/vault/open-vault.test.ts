// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// The Vault opens at a section or an agent's request through the resolver (R15). Each request is read by the real
// parser too, so one the resolver would refuse fails here, though the resolver is mocked.

import { afterEach, describe, expect, it, vi } from "vitest";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";

const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" })));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));

import { isPlanProblem, planDestination } from "@/app/deeplinks/destination-meta";
import { openVault, openVaultAt } from "./open-vault";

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

describe("openVaultAt", () => {
    it("opens the Vault on the use or ask waiting for the person, which the pane reads as the row to mark", async () => {
        await openVaultAt("use-4f2a9c7b-1d");
        expect(lastLink()).toBe("agentmux://vault/waiting/use-4f2a9c7b-1d");
        expect(resolve.mock.calls.at(-1)?.[1]).toEqual({ source: { kind: "person", via: "click" } });
        const read = parseLink("agentmux://vault/waiting/use-4f2a9c7b-1d");
        const plan = read.ok ? planDestination(read.link) : null;
        expect(plan && !isPlanProblem(plan) && plan.focusMeta).toEqual({ "vault:focus": "use-4f2a9c7b-1d" });
    });

    it("opens the Vault as it is with no id, or one a link can't carry", async () => {
        await openVaultAt(undefined);
        expect(lastLink()).toBe("agentmux://vault");
        resolve.mockResolvedValueOnce({ outcome: "refused", label: "", reason: { code: "invalid_link", text: "" } } as never);
        await openVaultAt("Not An Id");
        expect(lastLink()).toBe("agentmux://vault");
    });
});
