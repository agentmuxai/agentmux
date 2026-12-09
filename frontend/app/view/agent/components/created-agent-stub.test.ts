// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { resolveVendorEnvOverride, usesOwnModelServer } from "../providers/vendor-env";
import type { CreatedAgent } from "./AgentCreateForm";
import { createdAgentStub } from "./created-agent-stub";

const template = { id: "tpl", name: "Claude", slug: "claude", working_directory: "/tpl", model_vendor_base_url: "" } as any;
const created: CreatedAgent = {
    definitionId: "def-1",
    identityId: "",
    memoryId: "",
    name: "Local Llama",
    agentType: "host",
    model: "llama3.2:1b",
    slug: "local-llama",
    modelVendorBaseUrl: "http://127.0.0.1:11434",
};

describe("createdAgentStub", () => {
    it("carries the form's model server into the first launch's environment", () => {
        const stub = createdAgentStub(template, created);
        const override = resolveVendorEnvOverride(stub.model_vendor_base_url, "ANTHROPIC_BASE_URL");
        expect(override).toEqual(["ANTHROPIC_BASE_URL", "http://127.0.0.1:11434"]);
        expect(usesOwnModelServer("ANTHROPIC_BASE_URL", Object.fromEntries([override!]))).toBe(true);
    });

    it("carries a server's model as the agent's own flag, as the backend saves it", () => {
        expect(createdAgentStub({ ...template, provider_flags: "--verbose" }, created).provider_flags).toBe("--verbose --model llama3.2:1b");
        expect(createdAgentStub({ ...template, provider_flags: "--verbose" }, { ...created, modelVendorBaseUrl: "" }).provider_flags).toBe("--verbose");
    });

    it("does not keep the template's server when the form cleared it", () => {
        const stub = createdAgentStub({ ...template, model_vendor_base_url: "https://tpl.example" }, { ...created, modelVendorBaseUrl: "" });
        expect(stub.model_vendor_base_url).toBe("");
    });

    it("is the new row, not the template's folder or slug", () => {
        expect(createdAgentStub(template, created)).toMatchObject({ id: "def-1", slug: "local-llama", working_directory: "", parent_id: "tpl" });
    });
});
