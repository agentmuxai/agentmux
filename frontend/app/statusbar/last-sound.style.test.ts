// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The last sound's line is one short readout: the item is capped, and only the words between the agent's name and
 *  "4s ago" are cut, with an ellipsis (Kanban #49540). Component tests don't load SCSS, so this compiles the real
 *  stylesheet and checks the rules the markup (LastSoundStatus.tsx) relies on. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css;

describe("the last sound's stylesheet", () => {
    it("caps the item at a share of the bar", () => {
        const rule = css.match(/\.status-bar \.status-last-sound\s*\{([^}]*)\}/);
        expect(rule).not.toBeNull();
        expect(rule![1]).toMatch(/max-width:\s*min\(48ch,\s*40vw\);/);
    });

    it("cuts only the words in the middle, leaving the name and the time whole", () => {
        const what = css.match(/\.status-bar \.status-last-sound \.status-last-sound-what\s*\{([^}]*)\}/);
        expect(what).not.toBeNull();
        expect(what![1]).toMatch(/overflow:\s*hidden;/);
        expect(what![1]).toMatch(/text-overflow:\s*ellipsis;/);
        expect(what![1]).toMatch(/white-space:\s*nowrap;/);
        expect(what![1]).toMatch(/min-width:\s*0;/);
        const kept = css.match(/\.status-bar \.status-last-sound \.status-last-sound-name,\s*\.status-bar \.status-last-sound \.status-last-sound-age,[^{]*\{([^}]*)\}/);
        expect(kept).not.toBeNull();
        expect(kept![1]).toMatch(/flex:\s*none;/);
    });

    it("caps a widget's own words in the bar the same way", () => {
        expect(css).toMatch(/\.status-bar \.status-widget-item \.status-bar-item-text\s*\{[^}]*text-overflow:\s*ellipsis;/);
    });
});
