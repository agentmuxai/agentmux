// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { setPlatform } from "@/util/platformutil";
import { getCliCatalogEntry } from "./cli-catalog";
import { museSandboxNote, withMuseSandboxNote } from "./muse-sandbox-note";

describe("what Muse's sandbox needs, said before it is hit", () => {
    afterEach(() => setPlatform("darwin"));

    it("names the step and whether administrator rights are needed, on every platform", () => {
        setPlatform("win32");
        expect(museSandboxNote()).toMatch(/one-time setup.*administrator approval/);
        setPlatform("linux");
        expect(museSandboxNote()).toMatch(/Bubblewrap.*user namespaces.*administrator rights \(sudo\)/);
        setPlatform("darwin");
        expect(museSandboxNote()).toMatch(/no extra step and no administrator rights/);
    });

    it("adds the note after a sentence, and the Muse card's popover carries it", () => {
        setPlatform("win32");
        expect(withMuseSandboxNote("Asks you to sign in.")).toMatch(/^Asks you to sign in\. Muse runs commands/);
        expect(getCliCatalogEntry("muse")!.popoverMarkdown).toMatch(/one-time setup.*UAC/);
        setPlatform("darwin");
        expect(getCliCatalogEntry("muse")!.popoverMarkdown).toMatch(/no administrator rights/);
    });
});
