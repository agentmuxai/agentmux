// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The shipped drone templates, as the editor shows them.

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const DRONES = join(process.cwd(), "templates", "drones");

interface Node {
    id: string;
    data: { kind: string; task?: string };
}

describe("the shipped drone templates", () => {
    it("start every Agent step's task with words, also with its settings left empty", () => {
        const blankFirst: string[] = [];
        let agentSteps = 0;
        for (const id of readdirSync(DRONES)) {
            const graph = JSON.parse(readFileSync(join(DRONES, id, "graph.json"), "utf8")) as { nodes: Node[] };
            for (const node of graph.nodes.filter((n) => n.data.kind === "agent")) {
                agentSteps++;
                const unset = (node.data.task ?? "").replace(/\{\{param\.[^}]*\}\}/g, "");
                if (/^\s/.test(unset)) blankFirst.push(`${id}: ${node.id}`);
            }
        }
        expect(agentSteps).toBeGreaterThan(0);
        expect(blankFirst).toEqual([]);
    });

    it("have the release check see a release only once it is published", () => {
        const template = JSON.parse(readFileSync(join(DRONES, "agentmux.verify-release", "template.json"), "utf8")) as {
            trigger: { filter: { id: string } };
        };
        // A poll remembers an item by this field and takes one without it as no item. A draft has an `id` from the
        // start, so by `id` publishing it later looked like nothing new; `published_at` is null until then.
        expect(template.trigger.filter.id).toBe("published_at");
    });
});
