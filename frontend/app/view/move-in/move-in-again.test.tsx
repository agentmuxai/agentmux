// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the note after an undo says.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { UndoNote } from "./move-in-again";

afterEach(cleanup);

const said = (result: Partial<Parameters<typeof UndoNote>[0]["result"]>) =>
    render(() => <UndoNote result={{ undone: true, removed: [], workspaces: [], notes: [], ...result }} />).container
        .textContent ?? "";

describe("what an undo says it did", () => {
    it("counts one agent and one folder as one", () => {
        expect(said({ removed: ["Webby"], workspaces: ["/w"] })).toContain("Removed 1 agent and 1 folder,");
    });

    it("counts more than one as many", () => {
        expect(said({ removed: ["Webby", "Api"], workspaces: [] })).toContain("Removed 2 agents and 0 folders,");
    });

    it("says once that the agents it kept are stopped", () => {
        const text = said({ keptAgents: true, importsKept: 1, notes: ["the agents it made are kept, stopped"] });
        expect(text).toContain("1 imported session stays.");
        expect(text.match(/stopped/g)).toHaveLength(1);
    });
});
