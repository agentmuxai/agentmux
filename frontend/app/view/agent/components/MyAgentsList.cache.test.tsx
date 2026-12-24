// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent picker that opens after another one in the same window draws the last rows and definitions at once and
 * lets srv correct them: a slow srv call (a locked transcript store, a busy start) never holds the first frame back.
 */

import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import { renderHook } from "@solidjs/testing-library";
import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useAgentDefinitions } from "./agent-definition-hooks";
import { MyAgentsList } from "./MyAgentsList";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ListRecentSessionsCommand: vi.fn(), ListAgentDefinitionsCommand: vi.fn() },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/element/ProviderLogo", () => ({ ProviderLogo: () => null }));

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;

beforeEach(async () => {
    vi.clearAllMocks();
    ({ RpcApi } = await import("@/app/store/rpc-api"));
});

afterEach(() => cleanup());

const okResult = (rows: RecentSessionRow[]) => ({ rows, degraded: [] as string[] });
const makeRow = (overrides: Partial<RecentSessionRow> = {}): RecentSessionRow =>
    ({
        instance_id: "inst-1",
        instance_name: "Maks",
        definition_id: "def-claude",
        definition_name: "Claude Code",
        provider: "claude",
        working_directory: "/tmp/maks",
        identity_id: "",
        identity_name: "",
        memory_id: "",
        memory_name: "",
        block_id_hint: "",
        preview: "",
        node_count: 1,
        last_active_at: Date.now() - 60_000,
        has_snapshot: false,
        agent_created_at: Date.now() - 7_776_000_000,
        started_at: Date.now() - 3_600_000,
        model_vendor_base_url: "",
        session_id: "",
        snapshot_check_failed: false,
        agent_type: "",
        ...overrides,
    }) as RecentSessionRow;

function deferred<T>() {
    let resolve!: (v: T) => void;
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
}

describe("My agents list opened a second time in a window", () => {
    it("shows the last rows before srv answers, and the new ones after", async () => {
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValueOnce(okResult([makeRow()]));
        const first = render(() => <MyAgentsList onReattach={() => {}} />);
        await screen.findAllByTestId("agent-my-agents-entry");
        first.unmount();

        const slow = deferred<ReturnType<typeof okResult>>();
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockReturnValueOnce(slow.promise as never);
        const onFirstLoad = vi.fn();
        render(() => <MyAgentsList onReattach={() => {}} onFirstLoad={onFirstLoad} />);
        // The next frame: the cached row is there and the picker was told it has loaded, though srv has not answered.
        expect(screen.getAllByTestId("agent-my-agents-entry")).toHaveLength(1);
        await waitFor(() => expect(onFirstLoad).toHaveBeenCalledTimes(1));

        slow.resolve(okResult([makeRow(), makeRow({ instance_id: "inst-2", definition_id: "def-2", instance_name: "Zed" })]));
        await waitFor(() => expect(screen.getAllByTestId("agent-my-agents-entry")).toHaveLength(2));
    });

    it("does not keep a failed or degraded answer, so it never shows a false empty list", async () => {
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValueOnce({ rows: [], degraded: ["registry"] });
        const first = render(() => <MyAgentsList onReattach={() => {}} />);
        await screen.findByTestId("agent-my-agents-error");
        first.unmount();

        const slow = deferred<ReturnType<typeof okResult>>();
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockReturnValueOnce(slow.promise as never);
        const onFirstLoad = vi.fn();
        render(() => <MyAgentsList onReattach={() => {}} onFirstLoad={onFirstLoad} />);
        expect(onFirstLoad).not.toHaveBeenCalled();
        expect(screen.queryByTestId("agent-my-agents-entry")).toBeNull();
        slow.resolve(okResult([]));
        await waitFor(() => expect(onFirstLoad).toHaveBeenCalledTimes(1));
    });

    it("keeps each identity filter's rows apart", async () => {
        vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValueOnce(okResult([makeRow()]));
        const first = render(() => <MyAgentsList identityId={() => "id-a"} onReattach={() => {}} />);
        await screen.findAllByTestId("agent-my-agents-entry");
        first.unmount();

        vi.mocked(RpcApi.ListRecentSessionsCommand).mockReturnValueOnce(deferred<never>().promise);
        render(() => <MyAgentsList identityId={() => "id-b"} onReattach={() => {}} />);
        expect(screen.queryByTestId("agent-my-agents-entry")).toBeNull();
    });
});

describe("agent definitions in a picker opened a second time", () => {
    it("are there at once, with no first-load wait, and corrected when srv answers", async () => {
        const def = (id: string) => ({ id, name: id }) as never;
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValueOnce([def("a")]);
        const one = renderHook(() => useAgentDefinitions());
        const [, loadingOne] = one.result;
        expect(loadingOne()).toBe(true);
        await waitFor(() => expect(loadingOne()).toBe(false));
        one.cleanup();

        const slow = deferred<unknown[]>();
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockReturnValueOnce(slow.promise as never);
        const two = renderHook(() => useAgentDefinitions());
        const [agents, loading] = two.result;
        expect(loading()).toBe(false);
        expect(agents().map((a) => a.id)).toEqual(["a"]);
        slow.resolve([def("a"), def("b")]);
        await waitFor(() => expect(agents().map((a) => a.id)).toEqual(["a", "b"]));
        two.cleanup();
    });
});
