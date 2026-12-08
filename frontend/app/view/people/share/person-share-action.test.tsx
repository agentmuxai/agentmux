// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const list = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { KanbanListCommand: list } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { PersonShareAction } from "./person-share-action";
import { setShareApi, type ShareApi } from "./share-api";

function makeApi(shared: string[]) {
    const live = new Set(shared);
    return {
        people: vi.fn(async () => []),
        sharedWith: vi.fn(async () => []),
        refsSharedWith: vi.fn(async () => [...live]),
        grant: vi.fn(async () => {
            throw new Error("no");
        }),
        revoke: vi.fn(async () => true),
        restore: vi.fn(async () => true),
        subscribe: () => () => {},
    } satisfies ShareApi;
}

afterEach(() => {
    cleanup();
    setShareApi(null);
});

describe("PersonShareAction", () => {
    it("keeps the failure line when a grant is refused and the list is read again", async () => {
        list.mockResolvedValue({ boards: [{ id: "b1", name: "Main", archived: false }] });
        const api = makeApi([]);
        setShareApi(api);
        render(() => <PersonShareAction personId="acct:sam" />);
        fireEvent.click(screen.getByTestId("person-share-open"));
        const toggle = await screen.findByRole("switch", { name: /Main/ });
        const reads = api.refsSharedWith.mock.calls.length;
        fireEvent.click(toggle);
        await waitFor(() => expect(api.refsSharedWith.mock.calls.length).toBeGreaterThan(reads));
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.getByRole("alert").textContent).toBe("Sharing could not be changed.");
    });
});
