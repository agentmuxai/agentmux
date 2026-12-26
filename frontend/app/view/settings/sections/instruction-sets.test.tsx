// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Agents → Advanced → Instruction sets: the manager that left the Memory pane, found by its new name and the old one. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/view/bundle/bundle-manager", () => ({ BundleManager: () => <div data-testid="bundle-manager" /> }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => ({}) }));
vi.mock("@/app/store/dev-mode", () => ({ DEV_MODE_KEY: "app:devmode", devModeOn: () => false }));

import { SETTINGS_INDEX, searchSettings } from "../settings-index";
import { AGENTS_SETTINGS, AgentsSection } from "./agents-section";
import { INSTRUCTION_SETS_SETTING } from "./instruction-sets";

afterEach(cleanup);

describe("Instruction sets in Settings", () => {
    it("sits under Advanced in the Agents section, with the manager in a box of its own", () => {
        render(() => <AgentsSection />);
        const headers = [...document.querySelectorAll(".settings-subheader")].map((h) => h.textContent);
        expect(headers.at(-1)).toBe("Advanced");
        const row = document.getElementById(`setting-${INSTRUCTION_SETS_SETTING.id}`)!;
        expect(row).toBeTruthy();
        expect(row.querySelector('[data-testid="settings-instruction-sets"] [data-testid="bundle-manager"]')).toBeTruthy();
        expect(screen.getAllByText("Instruction sets").length).toBeGreaterThan(0);
    });

    it("is one of the Agents settings, named for its group", () => {
        expect(AGENTS_SETTINGS.instructionSets).toBe(INSTRUCTION_SETS_SETTING);
        expect(INSTRUCTION_SETS_SETTING.section).toBe("agents");
        expect(INSTRUCTION_SETS_SETTING.group).toBe("Advanced");
    });

    it("is found by the new name and by the old one", () => {
        for (const query of ["instruction sets", "bundles", "abf"]) {
            expect(searchSettings(SETTINGS_INDEX, query).some((e) => e.id === INSTRUCTION_SETS_SETTING.id)).toBe(true);
        }
    });
});
