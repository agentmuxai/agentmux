// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0
//
// The MSIX manifest's PublisherDisplayName must equal the Partner Center account's publisher display name verbatim, or the
// Store refuses the package ("The PublisherDisplayName element in the app manifest ... doesn't match your publisher display
// name"). It was "AgentMux" until the app moved to the company account on 2026-12-08, when v0.60.64's commit was refused.
// The build script checks the manifest it renders; this test keeps the template, the script's expected value and the name
// the Store wants in one place, and fails in the PR instead of at the next release.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (rel) => readFileSync(join(ROOT, rel), "utf8").replace(/\r\n/g, "\n");

/** What the Store account's publisher display name is: no period, whatever a sentence that quotes it ends with. */
const STORE_PUBLISHER_DISPLAY_NAME = "AgentMux Corp";

describe("the MSIX publisher display name", () => {
    it("is the Store account's name in the manifest template", () => {
        const template = read("packaging/msix/AppxManifest.xml.template");
        const found = [...template.matchAll(/<PublisherDisplayName>([^<]*)<\/PublisherDisplayName>/g)].map((m) => m[1]);
        expect(found).toEqual([STORE_PUBLISHER_DISPLAY_NAME]);
    });

    it("is the value the packaging script checks the rendered manifest against", () => {
        const script = read("scripts/package-msix.ps1");
        const m = /^\$EXPECTED_PUBLISHER_DISPLAY_NAME = "([^"]*)"/m.exec(script);
        expect(m?.[1]).toBe(STORE_PUBLISHER_DISPLAY_NAME);
    });
});
