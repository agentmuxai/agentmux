// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { getCliCatalogEntry } from "./cli-catalog";
import {
    containerImageForChoice,
    containerImageNote,
    defaultsToContainer,
    developerImageNote,
    DEVELOPER_CONTAINER_IMAGE,
    imageBlocksContainer,
    shouldPreselectContainer,
    type PreselectInput,
} from "./container-default";

const ok: PreselectInput = {
    templateType: "container",
    containerSupported: true,
    dockerAvailable: true,
    image: "public",
};

describe("shouldPreselectContainer", () => {
    it("picks container when everything works", () => {
        expect(shouldPreselectContainer(ok)).toBe(true);
    });

    it("accepts a locally cached image and an unknown answer", () => {
        expect(shouldPreselectContainer({ ...ok, image: "local" })).toBe(true);
        expect(shouldPreselectContainer({ ...ok, image: "unknown" })).toBe(true);
    });

    it("falls back to host when the registry refuses the image or does not have it", () => {
        expect(shouldPreselectContainer({ ...ok, image: "denied" })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, image: "not_found" })).toBe(false);
    });

    it("does not put a harness with an account sign-in in a container by the setting alone", () => {
        const byTheSetting: PreselectInput = { ...ok, templateType: "host", defaultContainer: true };
        expect(shouldPreselectContainer(byTheSetting)).toBe(true);
        expect(shouldPreselectContainer({ ...byTheSetting, containerByDefault: false })).toBe(false);
        // A remembered Container is shared. It does not preselect a harness the catalog keeps on the host.
        expect(shouldPreselectContainer({ ...byTheSetting, containerByDefault: false, lastChoice: "container" })).toBe(false);
        // The template's own container suggestion still does.
        expect(shouldPreselectContainer({ ...ok, containerByDefault: false })).toBe(true);
    });

    it("waits for the image check instead of guessing", () => {
        expect(shouldPreselectContainer({ ...ok, image: undefined })).toBe(false);
    });

    it("never picks container without Docker, without CLI support, or for a host template", () => {
        expect(shouldPreselectContainer({ ...ok, dockerAvailable: false })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, containerSupported: false })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: "host" })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: undefined })).toBe(false);
    });
});

describe("shouldPreselectContainer with a remembered choice", () => {
    it("lets an explicit Native win over a container template", () => {
        expect(shouldPreselectContainer({ ...ok, lastChoice: "host" })).toBe(false);
    });

    it("keeps an explicit Container for a template that suggests Native, while it can run", () => {
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: "container" })).toBe(true);
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: "container", dockerAvailable: false })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: "container", image: "denied" })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: "container", image: undefined })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: "container", containerSupported: false })).toBe(false);
    });

    it("follows the template when nothing was chosen", () => {
        expect(shouldPreselectContainer({ ...ok, lastChoice: null })).toBe(true);
        expect(shouldPreselectContainer({ ...ok, templateType: "host", lastChoice: null })).toBe(false);
    });
});

describe("imageBlocksContainer", () => {
    it("blocks only on a definite refusal", () => {
        expect(imageBlocksContainer("denied")).toBe(true);
        expect(imageBlocksContainer("not_found")).toBe(true);
        for (const s of ["local", "public", "unknown", undefined] as const) {
            expect(imageBlocksContainer(s)).toBe(false);
        }
    });
});

describe("containerImageNote", () => {
    it("says why, and what happens, when the image is blocked", () => {
        expect(containerImageNote("denied")).toMatch(/refuses access/);
        expect(containerImageNote("denied")).toMatch(/Native/);
        expect(containerImageNote("not_found")).toMatch(/wasn't found/);
    });

    it("says nothing otherwise", () => {
        for (const s of ["local", "public", "unknown", undefined] as const) {
            expect(containerImageNote(s)).toBeNull();
        }
    });
});

describe("the default container image", () => {
    const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../../..");
    const base = "ghcr.io/agentmuxai/agent-base:latest";

    it("is the same public base image in the catalog, the seed and the server", () => {
        expect(getCliCatalogEntry("claude")?.containerImage).toBe(base);

        const seed = JSON.parse(readFileSync(resolve(repoRoot, "crates/srv-core/agent-seed.json"), "utf8"));
        const claude = seed.agents.find((a: { id: string }) => a.id === "claude");
        expect(claude.container_image).toBe(base);

        const rust = readFileSync(resolve(repoRoot, "crates/srv-core/src/backend/container/image.rs"), "utf8");
        expect(rust).toContain(`pub const DEFAULT_AGENT_IMAGE: &str = "${base}";`);
    });

    it("is not the private image that bundles Claude Code", () => {
        const catalog = readFileSync(resolve(repoRoot, "frontend/app/view/agent/defaults/cli-catalog.ts"), "utf8");
        const seed = readFileSync(resolve(repoRoot, "crates/srv-core/agent-seed.json"), "utf8");
        expect(catalog).not.toContain("agent-claude");
        expect(seed).not.toContain("agent-claude");
    });
});

describe("the developer image choice", () => {
    it("asks for the developer image only for a container agent that chose it", () => {
        expect(containerImageForChoice("container", "developer")).toBe(DEVELOPER_CONTAINER_IMAGE);
        expect(containerImageForChoice("container", "standard")).toBeUndefined();
        expect(containerImageForChoice("host", "developer")).toBeUndefined();
    });

    it("says in words when the developer image can't be had, and nothing otherwise", () => {
        expect(developerImageNote("not_found")).toMatch(/isn't published for this version/);
        expect(developerImageNote("denied")).toMatch(/refuses access/);
        for (const ok of ["public", "local", "unknown", undefined] as const) expect(developerImageNote(ok)).toBeNull();
        expect(containerImageNote("not_found")).toMatch(/Native agents/);
    });
});


describe("the setting agents:defaultruntime", () => {
    it("leaves a new agent in a container unless it says native or host", () => {
        expect(defaultsToContainer(undefined)).toBe(true);
        expect(defaultsToContainer("container")).toBe(true);
        expect(defaultsToContainer("something else")).toBe(true);
        expect(defaultsToContainer(" Native ")).toBe(false);
        expect(defaultsToContainer("host")).toBe(false);
        expect(defaultsToContainer(true)).toBe(true);
    });

    it("makes the form default to a container for a host template when nobody chose", () => {
        const hostTemplate = { ...ok, templateType: "host", defaultContainer: true };
        expect(shouldPreselectContainer(hostTemplate)).toBe(true);
        expect(shouldPreselectContainer({ ...hostTemplate, templateType: undefined })).toBe(true);
    });

    it("never overrides what the person chose, and still needs a container that can run", () => {
        const hostTemplate = { ...ok, templateType: "host", defaultContainer: true };
        expect(shouldPreselectContainer({ ...hostTemplate, lastChoice: "host" })).toBe(false);
        expect(shouldPreselectContainer({ ...hostTemplate, dockerAvailable: false })).toBe(false);
        expect(shouldPreselectContainer({ ...hostTemplate, containerSupported: false })).toBe(false);
        expect(shouldPreselectContainer({ ...hostTemplate, image: "denied" })).toBe(false);
        expect(shouldPreselectContainer({ ...hostTemplate, image: undefined })).toBe(false);
    });

    it("leaves a host template on the host when the setting says native or is not given", () => {
        expect(shouldPreselectContainer({ ...ok, templateType: "host", defaultContainer: false })).toBe(false);
        expect(shouldPreselectContainer({ ...ok, templateType: "host" })).toBe(false);
    });
});
