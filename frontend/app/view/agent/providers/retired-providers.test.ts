// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A harness AgentMux no longer offers is in no provider list, catalog, access guide or seed, and an agent that used it is
 * told the same sentence srv refuses with.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { getCliCatalogEntry } from "@/app/view/agent/defaults/cli-catalog";
import { getProviderAccess, PROVIDER_ACCESS } from "@/app/view/agent/defaults/provider-access";
import { PROVIDERS } from "./catalog";
import { getProvider } from "./index";
import { retiredProviderFormat, retiredProviderReason, supersededProvider } from "./retired-providers";
import { withoutErrorCode } from "@/app/util/error-code";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../../../..");
// The earlier Antigravity integration. Antigravity CLI (`agy`) is offered and is not here.
const old = ["antigravity", "antigravity_cli", "Antigravity"];

describe("a harness AgentMux no longer offers", () => {
    it("is not a provider under any of its names", () => {
        for (const id of old) expect(getProvider(id), id).toBeUndefined();
        expect(Object.keys(PROVIDERS).filter((id) => /antigravity/i.test(id))).toEqual([]);
        for (const p of Object.values(PROVIDERS)) expect(p.styledOutputFormat).not.toBe("agy-stream-json");
        expect(getProvider("agy")?.styledOutputFormat).toBe("acp");
    });

    it("is in no card catalog and no free-access guide", () => {
        for (const id of old) {
            expect(getCliCatalogEntry(id), id).toBeNull();
            expect(getProviderAccess(id), id).toBeUndefined();
        }
        for (const id of Object.keys(PROVIDERS).filter((p) => p !== "agy")) expect(getCliCatalogEntry(id)?.popoverMarkdown ?? "").not.toMatch(/antigravity/i);
        expect(PROVIDER_ACCESS.filter((e) => /antigravity/i.test(e.provider))).toEqual([]);
        expect(JSON.stringify(PROVIDER_ACCESS).toLowerCase()).not.toContain("antigravity");
    });

    it("is not in the agent seed, which has Antigravity CLI (agy) instead", () => {
        const seed = JSON.parse(readFileSync(join(ROOT, "crates/srv-core/agent-seed.json"), "utf8"));
        const providers: string[] = seed.agents.map((a: { provider: string }) => a.provider);
        for (const id of old) expect(providers, id).not.toContain(id);
        expect(providers).toContain("agy");
    });

    it("has a reason for an agent that used it, and none for a harness that is offered", () => {
        for (const id of old) expect(retiredProviderReason(id), id).toMatch(/Google's own.*Antigravity CLI.*another harness/);
        for (const id of Object.keys(PROVIDERS)) expect(retiredProviderReason(id), id).toBeUndefined();
        expect(retiredProviderReason(undefined)).toBeUndefined();
    });

    it("still reads its history with the translator it was written for", () => {
        for (const id of old) expect(retiredProviderFormat(id), id).toBe("agy-stream-json");
        for (const id of Object.keys(PROVIDERS)) expect(retiredProviderFormat(id), id).toBeUndefined();
    });

    it("is told the sentence srv refuses with", () => {
        const rust = readFileSync(join(ROOT, "crates/srv-core/src/backend/providers.rs"), "utf8");
        const said = rust.match(/const RETIRED_ANTIGRAVITY: &str = "([^"]*)";/)?.[1];
        expect(said, "RETIRED_ANTIGRAVITY in providers.rs").toBeTruthy();
        expect(retiredProviderReason("antigravity")).toBe(said);
    });

    it("reads a refusal without the code srv puts in front", () => {
        expect(withoutErrorCode("INVALID_PROVIDER: Kimi is no longer available in AgentMux.")).toBe("Kimi is no longer available in AgentMux.");
        expect(withoutErrorCode("Start one, or run this agent on this computer instead.")).toBe("Start one, or run this agent on this computer instead.");
    });
});

describe("a harness another has replaced", () => {
    it("is not offered for a new agent, is not retired, and names its replacement", () => {
        expect(supersededProvider("gemini")).toBe("agy");
        expect(supersededProvider(" Gemini-CLI ")).toBe("agy");
        expect(supersededProvider("claude")).toBeUndefined();
        // An agent on it still starts: it has a provider and a catalog entry, and no retirement sentence.
        expect(retiredProviderReason("gemini")).toBeUndefined();
        expect(getProvider("gemini")).toBeDefined();
        expect(getCliCatalogEntry("gemini")).not.toBeNull();
        // A new install is not seeded with it.
        const seed = JSON.parse(readFileSync(join(ROOT, "crates/srv-core/agent-seed.json"), "utf8"));
        expect(seed.agents.map((a: { provider: string }) => a.provider)).not.toContain("gemini");
    });
});
