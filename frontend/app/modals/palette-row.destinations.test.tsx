// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Every destination the deep-link registry names has an icon; the palette row draws it as an icon,
// never as the icon name in the label's text. The Factory view's `custom@factory` is the case that
// fell through to a text glyph.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/block/pane-identity", () => ({ isLightThemeActive: () => false }));
vi.mock("@/app/keybindings", () => ({ shortcutFor: () => "" }));

import { openableViews } from "@/app/deeplinks/registry";
import type { CommandEntry } from "@/app/store/command-registry";
import { makeIconClass } from "@/util/util";
import { PaletteRow } from "./palette-row";

afterEach(cleanup);

describe("destination icons in the palette", () => {
    it("draws every destination's icon as an icon, not as its name text", () => {
        for (const view of openableViews()) {
            const expected = makeIconClass(view.icon, false);
            expect(expected, `${view.id} icon ${view.icon} must be an icon name`).not.toBeNull();
            const cmd: CommandEntry = {
                id: `dest:${view.id}`,
                label: view.labelKey,
                category: "View",
                icon: view.icon,
                execute: () => {},
            };
            const { container, unmount } = render(() => (
                <PaletteRow
                    row={{ cmd, index: 0, divider: false }}
                    id={`row-${view.id}`}
                    selected={false}
                    groupColumn={false}
                    onPick={() => {}}
                />
            ));
            const icon = container.querySelector(".command-palette-item-icon");
            expect(icon, `${view.id} row icon`).not.toBeNull();
            expect(icon!.tagName, `${view.id} row icon for ${view.icon}`).toBe("I");
            expect(icon!.textContent, `${view.id} icon name drawn as text`).toBe("");
            if (view.icon.includes("@")) expect(icon!.className, `${view.id} row icon classes`).toContain(expected!);
            unmount();
        }
    });
});
