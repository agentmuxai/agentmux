// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The "N new messages below" button floats over the chat timeline, so its ground must hide the messages under it.
 * The kit's accent fill is translucent, and `.chat-jump` is the positioning box behind it: it takes the opaque
 * `--elevated-bg-color`, like the agent transcript's New activity pill, without changing the button's accent colours
 * or its bottom-right place. The stylesheet is read as text, like NewActivityPill.style.test.ts.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const css = readFileSync(join(here, "chat.scss"), "utf8").replace(/\r\n/g, "\n");

/** The text of the first rule whose selector is `selector`. */
function rule(source: string, selector: string): string {
    const at = source.indexOf(`${selector} {`);
    expect(at, `${selector} is in the stylesheet`).toBeGreaterThanOrEqual(0);
    const open = source.indexOf("{", at);
    let depth = 1;
    let i = open + 1;
    while (depth > 0 && i < source.length) {
        if (source[i] === "{") depth++;
        else if (source[i] === "}") depth--;
        i++;
    }
    return source.slice(open + 1, i - 1);
}

describe("the new-messages jump button's ground", () => {
    const jump = rule(css, ".chat-jump");

    it("is the opaque elevated surface, so messages do not show through the button", () => {
        expect(jump).toMatch(/^\s*background: var\(--elevated-bg-color\);/m);
    });

    it("never takes the window-opacity surface or a transparent mix", () => {
        expect(jump).not.toMatch(/--main-bg-color/);
        expect(jump).not.toMatch(/transparent/);
    });

    it("keeps the button's accent colours and bottom-right place", () => {
        expect(jump).toMatch(/position: absolute;/);
        expect(jump).toMatch(/right: var\(--space-3\);/);
        expect(jump).toMatch(/bottom: var\(--space-2\);/);
        const timeline = readFileSync(join(here, "chat-timeline.tsx"), "utf8");
        expect(timeline).toMatch(/<Button tone="accent" density="compact" icon="arrow-down"/);
    });
});
