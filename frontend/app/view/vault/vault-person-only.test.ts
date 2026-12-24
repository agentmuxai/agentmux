// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the Vault pane asks in a confirm panel or a dialog is the person's to answer: each carries `operatorOnly`. */

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));

/** The opening tags of `name` in `source`, braces counted so that an arrow in an attribute does not end one. */
function openingTags(source: string, name: string): string[] {
    const tags: string[] = [];
    for (const match of source.matchAll(new RegExp(`<${name}(?=[\\s/>])`, "g"))) {
        let depth = 0;
        let end = match.index;
        for (; end < source.length; end++) {
            if (source[end] === "{") depth++;
            else if (source[end] === "}") depth--;
            else if (source[end] === ">" && depth === 0) break;
        }
        tags.push(source.slice(match.index, end + 1));
    }
    return tags;
}

describe("the Vault pane's confirms and dialogs", () => {
    const files = readdirSync(here).filter((f) => f.endsWith(".tsx") && !f.includes(".test."));

    it.each(["ConfirmPanel", "Modal"])("marks every %s as the person's own", (name) => {
        const found = files.flatMap((file) => openingTags(readFileSync(join(here, file), "utf8"), name).map((tag) => ({ file, tag })));
        expect(found.length).toBeGreaterThan(0);
        expect(found.filter(({ tag }) => !/\soperatorOnly(?=[\s/>=])/.test(tag)).map(({ file }) => file)).toEqual([]);
    });
});
