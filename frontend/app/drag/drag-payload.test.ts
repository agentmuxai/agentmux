// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import type { LayoutNode } from "@/layout/lib/types";
import { getCurrentDragPayload, setCurrentDragPayload } from "./drag-payload";

const here = dirname(fileURLToPath(import.meta.url));

describe("the payload of the drag in progress", () => {
    afterEach(() => setCurrentDragPayload(null));

    it("is what the drag's start set, until its end clears it", () => {
        expect(getCurrentDragPayload()).toBeNull();
        const tab = { kind: "tab", tabId: "t1", workspaceId: "w1" } as const;
        setCurrentDragPayload(tab);
        expect(getCurrentDragPayload()).toBe(tab);
        const tile = { kind: "tile", node: { id: "n1" } as LayoutNode, sourceTabId: "t1" } as const;
        setCurrentDragPayload(tile);
        expect(getCurrentDragPayload()).toBe(tile);
        setCurrentDragPayload(null);
        expect(getCurrentDragPayload()).toBeNull();
    });

    // The build picks one monitor per platform. Each must hand out this module's payload, not keep one of its own:
    // the type and the holder were once declared in each of the three.
    it.each(["win32", "darwin", "linux"])("the %s monitor re-exports this module's holder and declares none", (platform) => {
        const source = readFileSync(join(here, `CrossWindowDragMonitor.${platform}.tsx`), "utf8");
        expect(source).toMatch(/import \{ getCurrentDragPayload, setCurrentDragPayload, type DragItemPayload \} from "\.\/drag-payload";/);
        expect(source).toMatch(/^export \{ getCurrentDragPayload, setCurrentDragPayload \};$/m);
        expect(source).not.toMatch(/^(export )?type DragItemPayload\b/m);
        expect(source).not.toMatch(/^let \w*[dD]ragPayload\b/m);
    });
});
