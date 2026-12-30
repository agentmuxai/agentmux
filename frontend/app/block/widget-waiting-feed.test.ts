// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const live = vi.hoisted(() => ({ follow: vi.fn(), dispose: vi.fn() }));
vi.mock("./widget-waiting-live", () => ({ followWaiting: live.follow }));

import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";
import { waitingFeed } from "./widget-waiting-feed";

const pkg = (...granted: string[]) => ({ id: "acme.clock", granted }) as unknown as WidgetPackageInfo;
const settled = () => new Promise((r) => setTimeout(r, 20));

describe("what waits on the person, for a widget's pane", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        live.follow.mockImplementation(() => ({ dispose: live.dispose }));
    });

    it("is not followed for a widget that wasn't granted it", async () => {
        const feed = waitingFeed(pkg("agents:read"), () => {});
        expect(await feed.waiting()).toBeNull();
        expect(live.follow).not.toHaveBeenCalled();
        feed.end();
    });

    it("is followed for one that was, until its pane closes", async () => {
        const changed = vi.fn();
        const feed = waitingFeed(pkg("waiting:read"), changed);
        expect(await feed.waiting()).toEqual({ dispose: live.dispose });
        expect(live.follow).toHaveBeenCalledWith(changed);
        feed.end();
        await settled();
        expect(live.dispose).toHaveBeenCalledTimes(1);
        expect(await feed.waiting()).toBeNull();
    });

    it("is never followed when the pane closed before it was loaded", async () => {
        const feed = waitingFeed(pkg("waiting:read"), () => {});
        feed.end();
        await settled();
        expect(live.follow).not.toHaveBeenCalled();
    });
});
