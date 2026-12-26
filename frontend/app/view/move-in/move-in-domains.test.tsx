// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { DomainsPanel, type Domain, type DomainState } from "./move-in-domains";

afterEach(cleanup);

const domain = (id: string, folder: string, marks: { private?: boolean; skipped?: boolean } = {}): Domain => ({
    id,
    name: id,
    key: folder,
    folders: [folder],
    sessions: [],
    firstMs: null,
    lastMs: null,
    confidence: "clear",
    private: marks.private ?? false,
    skipped: marks.skipped ?? false,
});

function notes(domains: Domain[]): Record<string, string | undefined> {
    const state: DomainState = { version: 1, planId: "1-2", updatedMs: 1, domains };
    const { container } = render(() => (
        <DomainsPanel
            domains={{ state: () => state, busy: () => false, error: () => null, build: () => {}, edit: async () => true }}
            onEdited={() => {}}
        />
    ));
    const rows = [...container.querySelectorAll<HTMLElement>("[data-testid='move-in-domain-row']")];
    return Object.fromEntries(
        rows.map((row) => [row.dataset.domainId, row.querySelector("[data-testid='move-in-domain-held']")?.textContent])
    );
}

describe("domain rows inside a private folder", () => {
    it("says new sessions there are held, and names the private folder", () => {
        const shown = notes([
            domain("home", "/u/me", { private: true }),
            domain("site", "/u/me/site"),
            domain("near", "/u/mega"),
            domain("off", "/u/me/old", { skipped: true }),
        ]);
        expect(shown.site).toBe("New sessions here are held: /u/me is private");
        expect(shown.near).toBeUndefined();
        expect(shown.home).toBeUndefined();
        expect(shown.off).toBeUndefined();
    });

    it("says nothing under a folder that is only skipped", () => {
        expect(notes([domain("home", "/u/me", { skipped: true }), domain("site", "/u/me/site")]).site).toBeUndefined();
    });
});
