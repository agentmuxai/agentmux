// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A pane moved to another tab mounts there before the old one is disposed, both under one block id. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { beginShutdownLog, shutdownLogFor } from "./shutdown-log";
import { ShutdownOverlay } from "./ShutdownOverlay";

afterEach(() => cleanup());

describe("ShutdownOverlay, two panes of one block", () => {
    it("keeps the log for the newer pane when the older one goes, and drops it with the last", () => {
        beginShutdownLog("blk-closing");
        const older = render(() => <ShutdownOverlay blockId="blk-closing" />);
        const newer = render(() => <ShutdownOverlay blockId="blk-closing" />);

        older.unmount();
        expect(shutdownLogFor("blk-closing")).toBeTruthy();

        newer.unmount();
        expect(shutdownLogFor("blk-closing")).toBeUndefined();
    });
});
