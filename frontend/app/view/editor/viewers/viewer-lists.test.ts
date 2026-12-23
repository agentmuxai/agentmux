// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The viewers an agent can ask `Pane open` for are the Editor's own: srv's list and the MCP schema's both. */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { VIEWER_IDS } from "./viewer-choice";

const read = (path: string) => readFileSync(resolve(__dirname, "../../../../..", path), "utf8");
const strings = (list: string) => [...list.matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort();

describe("the pane API's viewer lists", () => {
    it("srv takes every viewer the Editor has", () => {
        const list = /const VIEWERS: \[&str; \d+\] = \[([^\]]+)\]/.exec(read("crates/srv/src/server/app_api/pane.rs"));
        expect(strings(list![1])).toEqual([...VIEWER_IDS].sort());
    });

    it("the MCP schema offers every viewer the Editor has", () => {
        const list = /"viewer":\s*\{ "type": "string", "enum": \[([^\]]+)\]/.exec(read("crates/mcp/src/tool_schemas.rs"));
        expect(strings(list![1])).toEqual([...VIEWER_IDS].sort());
    });
});
