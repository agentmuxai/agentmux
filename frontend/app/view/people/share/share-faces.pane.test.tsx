// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

const popover = vi.hoisted(() => ({ last: null as null | Record<string, unknown> }));
vi.mock("@/app/element/anchored-popover", () => ({
    AnchoredPopover: (props: Record<string, unknown> & { children?: unknown }) => {
        popover.last = props;
        return <div data-testid="popover">{props.children as never}</div>;
    },
}));

import { setShareApi, type ShareApi } from "./share-api";
import { ShareFaces } from "./share-faces";

const idle = {
    people: async () => [],
    sharedWith: async () => [],
    refsSharedWith: async () => [],
    grant: async () => {},
    revoke: async () => false,
    restore: async () => false,
    subscribe: () => () => {},
} satisfies ShareApi;

afterEach(() => {
    cleanup();
    setShareApi(null);
    popover.last = null;
});

describe("ShareFaces in a pane", () => {
    it("keeps its panel inside the pane it is in, narrowing to it", () => {
        setShareApi(idle);
        render(() => (
            <div data-blockid="pane-1" data-testid="pane">
                <ShareFaces kind="kanban_board" thingRef="board-1" title="Release" />
            </div>
        ));
        fireEvent.click(screen.getByTestId("share-open"));
        const props = popover.last as { containWithin: () => HTMLElement | null | undefined; fitWidth?: boolean; fitHeight?: boolean };
        expect(props.containWithin()).toBe(screen.getByTestId("pane"));
        expect(props.fitWidth).toBe(true);
        expect(props.fitHeight).toBe(true);
    });
});
