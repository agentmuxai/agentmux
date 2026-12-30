// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** What a tab behind another is called: its own view's name while that view stays mounted, else what its meta says. */

import { createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", async (importOriginal) => {
    const actual = await importOriginal<typeof import("@/app/store/global")>();
    return {
        ...actual,
        atoms: { ...actual.atoms, fullConfigAtom: () => ({ widgets: {} }) },
        MOS: { ...actual.MOS, getMuxObjectAtom: (oref: string) => () => ({ meta: { view: oref.split(":")[1] } }) },
    };
});
vi.mock("./pane-tab-persist", () => ({ persistTabInfo: () => {} }));

import { registerBlockComponentModel, setKeepAliveBlockDormant } from "@/app/store/block-component-registry";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { dronePaneTab } from "@/app/view/drone/drone";
import { createTabInfos } from "./pane-chrome-hooks";

registerPaneTab(dronePaneTab);

describe("a drone's tab behind another tab of its pane", () => {
    it("is called what the drone is called while its view is kept, and Drones once it is not", () => {
        // A block's view is its id, so each meta below says which it is.
        registerBlockComponentModel("drone", { viewModel: { blockId: "drone", viewName: () => "Nightly tidy-up" } } as never);
        const label = () =>
            createRoot((dispose) => {
                const ids = () => ["drone", "other"];
                const infos = createTabInfos({} as never, ids, ids, () => [], () => "other");
                const found = infos().get("drone")?.label;
                dispose();
                return found;
            });

        // Taken down behind the other tab: it opens on the cards again.
        expect(label()).toBe("Drones");

        // Kept mounted there (unsaved edits), on that drone: pane-leaf-members.tsx marks it so.
        setKeepAliveBlockDormant("drone", true);
        expect(label()).toBe("Nightly tidy-up");
        setKeepAliveBlockDormant("drone", false);
    });
});
